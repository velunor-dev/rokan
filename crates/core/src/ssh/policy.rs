//! Per-dial SSH authentication and host trust policy.
//!
//! Check lock state and every pinned hop revision together under the vault mutex
//! before releasing credentials or prompt answers, accepting or storing host keys,
//! and authorizing signatures. The transport checks both before signing and before
//! sending. Changes after the second check cannot recall a queued signature.
//! Trials pin saved jumps and the edited profile's edit_version. Keep may use a
//! stored password only for the unchanged login target or proxy.
//!
//! Only interactive unknown keys prompt. Judge again after confirmation and store
//! only while unknown. Preserve accepted keys, endpoints, trust records and file
//! choices in hop order for ConnectionManager reuse checks. Run blocking reads off
//! the executor. Check regular files before and after opening: a FIFO substituted
//! in between can still block a worker, though the dial remains cancellable.
//!
//! A target with an expected fingerprint is judged by that alone. Another key is refused even when it is trusted, before
//! any login and without a key to review. The expected one replaces what is trusted for the endpoint, unless a
//! known_hosts file speaks against it, and uses the expectation up. A trial only compares and stores nothing, since the
//! login can still fail. The keys known so far are not offered then: they would make the server present a key of their
//! type instead of the one whose fingerprint it printed.
//!
//! Filter agents on every unattended hop and skip hardware keys before signing.
//! Alternative probes exclude by public key data across stored and agent identities.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rokan_ssh::auth::{AuthError, AuthKind, KbdRequest};
use rokan_ssh::known_hosts::KnownHostsFile;
use rokan_ssh::transport::ConnectSpec;
use rokan_ssh::trust::{OpenSshFile, TrustState, decide};
use rokan_ssh::{BoxFuture, Endpoint, Interaction};
use ssh_key::{HashAlg, PrivateKey, PublicKey};
use tokio::runtime::Handle;
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::manager::Key;
use super::{HostKeyPrompt, Mode, UserPrompts};
use crate::connections::{ConnectionError, SecretChange};
use crate::vault::open::Vault;

#[derive(Debug, Clone)]
pub(super) struct Hop {
    pub(super) connection: Uuid,
    pub(super) endpoint: Endpoint,
    pub(super) user: String,
    pub(super) auth: Vec<AuthKind>,
    pub(super) known_hosts: Option<Vec<PathBuf>>,
    pub(super) expected: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) enum Refusal {
    Key {
        connection: Uuid,
        endpoint: Endpoint,
        state: TrustState,
        fingerprint: String,
        key: Box<PublicKey>,
        revision: u64,
    },
    Unexpected {
        connection: Uuid,
        endpoint: Endpoint,
    },
}

pub(super) struct Accepted {
    pub(super) endpoint: Endpoint,
    pub(super) known_hosts: Option<Vec<PathBuf>>,
    pub(super) key: PublicKey,
    pub(super) rokan: Vec<PublicKey>,
}

pub(super) struct Policy {
    pub(super) vault: Arc<Mutex<Vault>>,
    pub(super) prompts: Arc<dyn UserPrompts>,
    pub(super) home: PathBuf,
    pub(super) locked: Arc<watch::Sender<bool>>,
    pub(super) runtime: Handle,
    pub(super) mode: Mode,
    pub(super) route: Key,
    pub(super) hops: Vec<Hop>,
    pub(super) known: Vec<Vec<PublicKey>>,
    pub(super) pinned: Option<Vec<PublicKey>>,
    pub(super) method: Mutex<Option<rokan_collect::manage::LoginMethod>>,
    pub(super) presented: Mutex<Vec<Accepted>>,
    pub(super) refusal: Mutex<Option<Refusal>>,
    pub(super) stale: AtomicBool,
    pub(super) trial: Option<Trial>,
    pub(super) banners: bool,
    pub(super) last_banner: Mutex<Option<(usize, String)>>,
    pub(super) excluded: Option<PublicKey>,
}

pub(super) struct Trial {
    pub(super) saved: Option<(Uuid, u64)>,
    pub(super) password: SecretChange,
    pub(super) proxy_password: SecretChange,
    pub(super) same_login: bool,
    pub(super) same_proxy: bool,
}

enum Secret {
    Given(Zeroizing<String>),
    Stored(Uuid),
    Missing,
}

type Fetch = fn(&Vault, Uuid) -> Result<Option<Zeroizing<String>>, ConnectionError>;

impl Trial {
    fn secret(&self, change: &SecretChange, same: bool) -> Secret {
        match (change, self.saved) {
            (SecretChange::Set(password), _) => Secret::Given(password.clone()),
            (SecretChange::Keep, Some((saved, _))) if same => Secret::Stored(saved),
            _ => Secret::Missing,
        }
    }
}

pub(super) fn judge(
    vault: &Mutex<Vault>,
    home: &Path,
    known_hosts: Option<&[PathBuf]>,
    endpoint: &Endpoint,
    key: &PublicKey,
) -> Result<(TrustState, Vec<PublicKey>), ConnectionError> {
    let rokan = vault.lock().unwrap().trusted_host_keys(endpoint)?;
    Ok((decide(endpoint, key, &rokan, &openssh_files(home, known_hosts)), rokan))
}

pub(super) fn same_keys(a: &[PublicKey], b: &[PublicKey]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.key_data() == b.key_data())
}

pub(super) fn known_keys(vault: &Mutex<Vault>, home: &Path, hop: &Hop) -> Vec<PublicKey> {
    if hop.expected.is_some() {
        return Vec::new();
    }
    let mut keys = vault.lock().unwrap().trusted_host_keys(&hop.endpoint).unwrap_or_default();
    for file in openssh_files(home, hop.known_hosts.as_deref()) {
        if let OpenSshFile::Parsed { file, .. } = file {
            keys.extend(file.lookup(&hop.endpoint).keys);
        }
    }
    keys
}

pub(super) async fn off_executor<T: Send + 'static>(runtime: &Handle, work: impl FnOnce() -> T + Send + 'static) -> T {
    match runtime.spawn_blocking(work).await {
        Ok(value) => value,
        Err(error) => std::panic::resume_unwind(error.into_panic()),
    }
}

pub(super) fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

pub fn native_path(path: &Path, os: &str) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    if os == "windows" {
        !bytes.starts_with(b"/")
    } else {
        !bytes.starts_with(br"\\") && !matches!(bytes, [drive, b':', ..] if drive.is_ascii_alphabetic())
    }
}

pub(super) fn openssh_files(home: &Path, known_hosts: Option<&[PathBuf]>) -> Vec<OpenSshFile> {
    let (paths, explicit) = match known_hosts.filter(|paths| paths.iter().all(|path| native_path(path, std::env::consts::OS))) {
        Some(paths) => (paths.to_vec(), true),
        None => (vec![home.join(".ssh/known_hosts"), home.join(".ssh/known_hosts2")], false),
    };
    paths
        .into_iter()
        .map(|path| match read_regular(&path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => OpenSshFile::Parsed {
                    file: KnownHostsFile::parse(&text),
                    path,
                },
                Err(_) => OpenSshFile::Unreadable {
                    path,
                    error: "not valid UTF-8".to_owned(),
                },
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => OpenSshFile::Missing { path, explicit },
            Err(error) => OpenSshFile::Unreadable {
                path,
                error: error.to_string(),
            },
        })
        .collect()
}

fn read_regular(path: &Path) -> std::io::Result<Vec<u8>> {
    let not_regular = || std::io::Error::other("not a regular file");
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_regular());
    }
    let mut file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl Policy {
    pub(super) fn configure(&self, mut spec: ConnectSpec) -> ConnectSpec {
        for hop in &self.hops {
            log::info!(target: "ssh.connect", "start conn={} host={:?} port={}", hop.connection, hop.endpoint.host, hop.endpoint.port);
        }
        if self.mode == Mode::Unattended {
            spec.agent = None;
            for hop in &mut spec.hops {
                hop.auth.retain(|kind| matches!(kind, AuthKind::Password | AuthKind::PublicKey(_)));
            }
        }
        spec
    }

    fn unlocked(&self) -> Result<(), AuthError> {
        if *self.locked.borrow() { Err(AuthError::Locked) } else { Ok(()) }
    }

    async fn with_vault<T: Send + 'static>(&self, read: impl FnOnce(&Vault) -> T + Send + 'static) -> Result<T, AuthError> {
        let (vault, locked, route) = (self.vault.clone(), self.locked.clone(), self.route.clone());
        let saved = self.trial.as_ref().and_then(|trial| trial.saved);
        let read = off_executor(&self.runtime, move || {
            let vault = vault.lock().unwrap();
            if *locked.borrow() {
                return Err(AuthError::Locked);
            }
            let current = route
                .iter()
                .all(|&(id, revision)| matches!(vault.get_connection(id), Ok(Some(profile)) if profile.revision == revision))
                && saved.is_none_or(|(id, version)| matches!(vault.get_connection(id), Ok(Some(profile)) if profile.edit_version == version));
            Ok(current.then(|| read(&vault)))
        })
        .await?;
        read.ok_or_else(|| {
            self.stale.store(true, Ordering::SeqCst);
            AuthError::Cancelled
        })
    }

    async fn current(&self) -> Result<(), AuthError> {
        self.with_vault(|_| ()).await
    }

    async fn secret(&self, secret: Secret, read: Fetch) -> Result<Option<Zeroizing<String>>, AuthError> {
        let fetched = self.with_vault(move |vault| match secret {
            Secret::Given(password) => Ok(Some(password)),
            Secret::Stored(id) => read(vault, id),
            Secret::Missing => Ok(None),
        });
        fetched.await?.map_err(credential)
    }

    async fn judged(&self, hop: usize, endpoint: &Endpoint, key: &PublicKey) -> Option<(TrustState, Vec<PublicKey>)> {
        let (vault, home, known_hosts) = (self.vault.clone(), self.home.clone(), self.hops[hop].known_hosts.clone());
        let (endpoint, key) = (endpoint.clone(), key.clone());
        off_executor(&self.runtime, move || judge(&vault, &home, known_hosts.as_deref(), &endpoint, &key).ok()).await
    }

    async fn trust_expected(&self, hop: usize, endpoint: &Endpoint, key: &PublicKey, fingerprint: String) -> Option<(TrustState, Vec<PublicKey>)> {
        let (home, known_hosts) = (self.home.clone(), self.hops[hop].known_hosts.clone());
        let files = off_executor(&self.runtime, move || openssh_files(&home, known_hosts.as_deref())).await;
        let saved = self.trial.is_none().then_some(self.hops[hop].connection);
        let (endpoint, key) = (endpoint.clone(), key.clone());
        let trusted = self.with_vault(move |vault| {
            let keys = vec![key];
            let state = decide(&endpoint, &keys[0], &keys, &files);
            if state == TrustState::Trusted
                && let Some(id) = saved
            {
                vault.replace_host_key(&endpoint, &keys[0])?;
                vault.clear_expected_host_key(id, &fingerprint)?;
            }
            Ok::<_, ConnectionError>((state, keys))
        });
        trusted.await.ok()?.ok()
    }

    fn target(&self) -> Uuid {
        self.hops[self.hops.len() - 1].connection
    }
}

fn credential(error: impl std::fmt::Display) -> AuthError {
    AuthError::Credential(error.to_string())
}

impl Interaction for Policy {
    fn interactive(&self) -> bool {
        self.mode == Mode::Interactive
    }

    fn known_host_keys(&self, hop: usize, _endpoint: &Endpoint) -> Vec<PublicKey> {
        self.known[hop].clone()
    }

    fn verify_host_key<'a>(&'a self, hop: usize, endpoint: &'a Endpoint, key: &'a PublicKey) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            if self.unlocked().is_err()
                || self
                    .pinned
                    .as_ref()
                    .is_some_and(|keys| keys.get(hop).is_none_or(|expected| expected.key_data() != key.key_data()))
            {
                return false;
            }
            let connection = self.hops[hop].connection;
            let judged = match &self.hops[hop].expected {
                Some(expected) if *expected != fingerprint(key) => {
                    log::info!(target: "ssh.connect", "host key conn={connection} decision=unexpected");
                    *self.refusal.lock().unwrap() = Some(Refusal::Unexpected {
                        connection,
                        endpoint: endpoint.clone(),
                    });
                    return false;
                }
                Some(expected) => self.trust_expected(hop, endpoint, key, expected.clone()).await,
                None => self.judged(hop, endpoint, key).await,
            };
            let Some((mut state, mut rokan)) = judged else {
                return false;
            };
            if state == TrustState::Unknown && self.pinned.is_some() && hop + 1 == self.hops.len() && endpoint.port != self.hops[hop].endpoint.port {
                state = TrustState::Trusted;
            }
            if state == TrustState::Unknown && self.mode == Mode::Interactive && self.pinned.is_none() {
                let prompt = HostKeyPrompt {
                    connection,
                    endpoint: endpoint.clone(),
                    algorithm: key.algorithm().as_str().to_owned(),
                    fingerprint: fingerprint(key),
                };
                if self.prompts.confirm_new_host_key(&prompt).await {
                    let Some(again) = self.judged(hop, endpoint, key).await else {
                        return false;
                    };
                    (state, rokan) = again;
                    if state == TrustState::Unknown {
                        let (stored_endpoint, stored_key) = (endpoint.clone(), key.clone());
                        let stored = self
                            .with_vault(move |vault| vault.trust_host_key_if_unknown(&stored_endpoint, &stored_key))
                            .await;
                        (state, rokan) = match stored {
                            Ok(Ok(true)) => (TrustState::Trusted, vec![key.clone()]),
                            Ok(Ok(false)) => match self.judged(hop, endpoint, key).await {
                                Some(judged) => judged,
                                None => return false,
                            },
                            Ok(Err(_)) | Err(_) => return false,
                        };
                    }
                }
            }
            let decision = match &state {
                TrustState::Trusted => "trusted",
                TrustState::Unknown => "unknown",
                TrustState::Mismatch { .. } => "mismatch",
                TrustState::Revoked => "revoked",
                TrustState::Undecidable(_) => "undecidable",
            };
            log::info!(target: "ssh.connect", "host key conn={connection} decision={decision}");
            if state == TrustState::Trusted {
                if self.current().await.is_err() {
                    return false;
                }
                self.presented.lock().unwrap().push(Accepted {
                    endpoint: endpoint.clone(),
                    known_hosts: self.hops[hop].known_hosts.clone(),
                    key: key.clone(),
                    rokan,
                });
                return true;
            }
            *self.refusal.lock().unwrap() = Some(Refusal::Key {
                connection,
                endpoint: endpoint.clone(),
                state,
                fingerprint: fingerprint(key),
                key: Box::new(key.clone()),
                revision: self.route.get(hop).map_or(0, |&(_, revision)| revision),
            });
            false
        })
    }

    fn password<'a>(&'a self, hop: usize, _endpoint: &'a Endpoint, user: &'a str) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>> {
        Box::pin(async move {
            self.unlocked()?;
            let connection = self.hops[hop].connection;
            let secret = match &self.trial {
                Some(trial) if hop == self.hops.len() - 1 => trial.secret(&trial.password, trial.same_login),
                _ => Secret::Stored(connection),
            };
            match self.secret(secret, Vault::connection_password).await? {
                Some(password) => Ok(Some(password)),
                None if self.mode == Mode::Interactive => {
                    let answer = self.prompts.password(connection, user).await;
                    self.current().await?;
                    Ok(answer)
                }
                None => Err(AuthError::InteractionRequired),
            }
        })
    }

    fn private_key<'a>(&'a self, _hop: usize, key: Uuid) -> BoxFuture<'a, Result<Arc<PrivateKey>, AuthError>> {
        Box::pin(async move {
            self.unlocked()?;
            let read = move |vault: &Vault| vault.private_key(key);
            let key = self.with_vault(read).await?.map_err(credential)?;
            if self.mode == Mode::Unattended && key.algorithm().as_str().starts_with("sk-") {
                return Err(credential("hardware key requires interaction"));
            }
            Ok(Arc::new(key))
        })
    }

    fn keyboard_interactive<'a>(&'a self, hop: usize, request: &'a KbdRequest) -> BoxFuture<'a, Result<Option<Vec<Zeroizing<String>>>, AuthError>> {
        Box::pin(async move {
            self.current().await?;
            let answers = self.prompts.keyboard_interactive(self.hops[hop].connection, request).await;
            self.current().await?;
            Ok(answers)
        })
    }

    fn proxy_password<'a>(&'a self) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>> {
        Box::pin(async move {
            self.unlocked()?;
            let secret = match &self.trial {
                Some(trial) => trial.secret(&trial.proxy_password, trial.same_proxy),
                None => Secret::Stored(self.target()),
            };
            self.secret(secret, Vault::proxy_password).await
        })
    }

    fn authorize_signature<'a>(&'a self, _hop: usize) -> BoxFuture<'a, Result<(), AuthError>> {
        Box::pin(self.current())
    }

    fn banner(&self, hop: usize, text: &str) {
        if self.banners && self.mode != Mode::Unattended {
            *self.last_banner.lock().unwrap() = Some((hop, text.chars().take(4096).collect()));
            self.prompts.banner(self.target(), self.hops[hop].connection, text);
        }
    }

    fn excluded(&self, key: &PublicKey) -> bool {
        self.excluded.as_ref().is_some_and(|excluded| excluded.key_data() == key.key_data())
    }

    fn authenticated(&self, hop: usize, kind: &AuthKind) {
        use rokan_collect::manage::LoginMethod;
        if hop + 1 == self.hops.len() {
            *self.method.lock().unwrap() = Some(match kind {
                AuthKind::Password => LoginMethod::Password,
                AuthKind::KeyboardInteractive => LoginMethod::KeyboardInteractive,
                AuthKind::PublicKey(_) | AuthKind::Agent(_) => LoginMethod::Publickey,
            });
        }
    }
}

#[test]
fn foreign_paths_fall_back() {
    for (path, windows, unix) in [
        (r"C:\k", true, false),
        (r"\\server\share\k", true, false),
        ("/k", false, true),
        ("relative", true, true),
        ("~/team/k", true, true),
        (r"\\.\pipe\openssh-ssh-agent", true, false),
        (r"\\?\C:\k", true, false),
        ("C:/k", true, false),
        ("d:k", true, false),
        ("team:k", true, true),
    ] {
        assert_eq!(native_path(Path::new(path), "windows"), windows);
        assert_eq!(native_path(Path::new(path), "macos"), unix);
    }
    let home = tempfile::tempdir().unwrap();
    let foreign = if cfg!(windows) { "/k" } else { r"C:\k" };
    let files = openssh_files(home.path(), Some(&[home.path().join("local"), foreign.into()]));
    assert_eq!(files.len(), 2);
    for (file, name) in files.iter().zip(["known_hosts", "known_hosts2"]) {
        assert!(matches!(file, OpenSshFile::Missing { path, explicit: false } if path == &home.path().join(".ssh").join(name)));
    }
}
