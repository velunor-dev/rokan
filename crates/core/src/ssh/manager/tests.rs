use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rokan_import::Incomplete;
use rokan_ssh::auth::{AuthError, KbdRequest};
use rokan_ssh::transport::{ConnectError, ProxyKind};
use rokan_ssh::trust::{KeySource, KnownKey, TrustState, Undecidable};
use rokan_ssh::{BoxFuture, Interaction};
use rokan_ssh_testkit::{ExecAnswers, HttpProxy, HttpReply, Relay, ServerConfig, Solicited, TestServer, ed25519_key};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::*;
use crate::connections::{AuthRef, ConnectionDraft, Deployment, ProxyConfig, SecretChange, VerifyStatus, WriteStatus};
use crate::datadir::DataDir;
use crate::keys::KeyInfo;
use crate::keystore::{KeyStore, MemoryKeyStore};
use crate::ssh::HostKeyPrompt;
use crate::testing::{draft_of, server_key, test_connection};
use crate::vault::keychain::Unlock;
use crate::vault::open::OpenOutcome;
use crate::vault::password::TEST_PARAMS;
use crate::vault::recovery::RecoveryError;
use crate::vault::secrets::{FIELD_PRIVATE, RECORD_KEY};

mod host_key;

const WAIT: Duration = Duration::from_secs(5);
const PROMPT: Uuid = Uuid::from_u128(0x7e57);

type Hook = Box<dyn FnOnce() + Send>;

pub(crate) struct Prompts {
    confirm: bool,
    password: Option<String>,
    hang_password: bool,
    panic_first_password: bool,
    on_confirm: Mutex<Option<Hook>>,
    on_password: Mutex<Option<Hook>>,
    confirms: AtomicUsize,
    passwords: AtomicUsize,
    others: AtomicUsize,
    password_asked: Notify,
    prompted: Mutex<Vec<(&'static str, Uuid)>>,
    password_drops: AtomicUsize,
}

struct Dropped<'a>(&'a AtomicUsize);

impl Drop for Dropped<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Default for Prompts {
    fn default() -> Self {
        Prompts {
            confirm: true,
            password: None,
            hang_password: false,
            panic_first_password: false,
            on_confirm: Mutex::new(None),
            on_password: Mutex::new(None),
            confirms: AtomicUsize::new(0),
            passwords: AtomicUsize::new(0),
            others: AtomicUsize::new(0),
            password_asked: Notify::new(),
            prompted: Mutex::default(),
            password_drops: AtomicUsize::new(0),
        }
    }
}

impl Prompts {
    fn calls(&self) -> usize {
        self.confirms.load(Ordering::SeqCst) + self.passwords.load(Ordering::SeqCst) + self.others.load(Ordering::SeqCst)
    }

    fn record(&self, kind: &'static str, connection: Uuid) {
        self.prompted.lock().unwrap().push((kind, connection));
    }

    pub(crate) fn answering(password: &str) -> Prompts {
        Prompts {
            password: Some(password.to_owned()),
            ..Prompts::default()
        }
    }

    pub(crate) fn prompted(&self, kind: &str) -> Vec<Uuid> {
        let prompted = self.prompted.lock().unwrap();
        prompted.iter().filter(|(k, _)| *k == kind).map(|(_, connection)| *connection).collect()
    }
}

impl UserPrompts for Prompts {
    fn confirm_new_host_key<'a>(&'a self, prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        self.record("confirm", prompt.connection);
        self.confirms.fetch_add(1, Ordering::SeqCst);
        if let Some(hook) = self.on_confirm.lock().unwrap().take() {
            hook();
        }
        Box::pin(async move { self.confirm })
    }

    fn password<'a>(&'a self, connection: Uuid, _user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        self.record("password", connection);
        let asked = self.passwords.fetch_add(1, Ordering::SeqCst);
        assert!(!(self.panic_first_password && asked == 0), "prompt failed");
        if let Some(hook) = self.on_password.lock().unwrap().take() {
            hook();
        }
        self.password_asked.notify_one();
        let dropped = Dropped(&self.password_drops);
        Box::pin(async move {
            let _dropped = dropped;
            if self.hang_password {
                std::future::pending::<()>().await;
            }
            self.password.clone().map(Zeroizing::new)
        })
    }

    fn keyboard_interactive<'a>(&'a self, connection: Uuid, _request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        self.record("keyboard-interactive", connection);
        if let Some(answer) = self.password.clone() {
            return Box::pin(async move { Some(vec![Zeroizing::new(answer)]) });
        }
        self.others.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { None })
    }

    fn banner(&self, connection: Uuid, hop: Uuid, _text: &str) {
        self.record("banner", connection);
        self.record("banner-hop", hop);
        self.others.fetch_add(1, Ordering::SeqCst);
    }
}

struct Env {
    _data: tempfile::TempDir,
    home: tempfile::TempDir,
    vault: Arc<Mutex<Vault>>,
    server: TestServer,
    prompts: Arc<Prompts>,
    manager: Arc<ConnectionManager>,
    id: Uuid,
}

type Opened = (SessionChannel, UnboundedReceiver<ChannelEvent>);

fn other_key() -> PublicKey {
    ed25519_key(0xB1).public_key().clone()
}

async fn env(prompts: Prompts) -> Env {
    env_on(ServerConfig::default(), prompts).await
}

async fn env_on(config: ServerConfig, prompts: Prompts) -> Env {
    let (data, vault) = crate::testing::vault();
    env_in(config, prompts, data, vault).await
}

async fn env_in(config: ServerConfig, prompts: Prompts, data: tempfile::TempDir, vault: Vault) -> Env {
    let server = TestServer::start(config).await;
    let id = test_connection(&vault, server.port());
    let vault = Arc::new(Mutex::new(vault));
    let home = tempfile::tempdir().unwrap();
    let prompts = Arc::new(prompts);
    let manager = manager(&vault, &home, &prompts);
    Env {
        _data: data,
        home,
        vault,
        server,
        prompts,
        manager,
        id,
    }
}

fn manager(vault: &Arc<Mutex<Vault>>, home: &tempfile::TempDir, prompts: &Arc<Prompts>) -> Arc<ConnectionManager> {
    ConnectionManager::new(vault.clone(), Handle::current(), home.path().to_owned(), prompts.clone(), Settings::default())
}

impl Env {
    fn endpoint(&self) -> Endpoint {
        Endpoint {
            host: "127.0.0.1".to_owned(),
            port: self.server.port(),
        }
    }

    fn vault(&self) -> std::sync::MutexGuard<'_, Vault> {
        self.vault.lock().unwrap()
    }

    fn trust(&self) {
        assert!(self.vault().trust_host_key_if_unknown(&self.endpoint(), &server_key()).unwrap());
    }

    fn store_password(&self, password: Option<&str>) {
        self.vault().set_connection_password(self.id, password).unwrap();
    }

    fn trusted(&self) -> Vec<ssh_key::public::KeyData> {
        let keys = self.vault().trusted_host_keys(&self.endpoint()).unwrap();
        keys.iter().map(|k| k.key_data().clone()).collect()
    }

    fn edit(&self, change: impl FnOnce(&mut ConnectionDraft)) {
        let vault = self.vault();
        let mut draft = draft_of(&vault.get_connection(self.id).unwrap().unwrap());
        change(&mut draft);
        vault.update_connection(self.id, draft).unwrap();
    }

    fn add_jump(&self, incomplete: Vec<Incomplete>) -> Uuid {
        let vault = self.vault();
        let mut draft = draft_of(&vault.get_connection(self.id).unwrap().unwrap());
        draft.name = "jump".to_owned();
        draft.incomplete = incomplete;
        let jump = vault.create_connection(draft).unwrap().id;
        drop(vault);
        self.edit(|draft| draft.jump = vec![jump]);
        jump
    }

    fn known_hosts(&self) -> PathBuf {
        self.home.path().join(".ssh/known_hosts")
    }

    fn known_hosts_line(&self, marker: &str, key: &PublicKey) -> String {
        format!("{marker}[127.0.0.1]:{} {}", self.server.port(), key.to_openssh().unwrap())
    }

    fn write_known_hosts(&self, text: &str) {
        fs::create_dir_all(self.home.path().join(".ssh")).unwrap();
        fs::write(self.known_hosts(), text).unwrap();
    }

    async fn open(&self, mode: Mode) -> Result<Opened, ManagerError> {
        open(&self.manager, self.id, mode).await
    }

    async fn stream(&self, mode: Mode) -> Result<StreamChannel, ManagerError> {
        let target = StreamTarget::Subsystem("echo".to_owned());
        self.manager.open_stream(self.id, mode, ChannelOwner::Forward(Uuid::nil()), target).await
    }

    fn policy(&self) -> Policy {
        let profile = self.vault().get_connection(self.id).unwrap().unwrap();
        Policy {
            vault: self.vault.clone(),
            prompts: self.prompts.clone(),
            home: self.home.path().to_owned(),
            locked: self.manager.locked.clone(),
            runtime: Handle::current(),
            mode: Mode::Interactive,
            route: vec![(profile.id, profile.revision)],
            hops: vec![hop(profile)],
            known: vec![Vec::new()],
            pinned: None,
            method: Mutex::default(),
            presented: Mutex::default(),
            refusal: Mutex::default(),
            stale: Default::default(),
            trial: None,
            banners: true,
            last_banner: Mutex::new(None),
            excluded: None,
        }
    }

    fn saved(&self) -> (Option<(Uuid, u64)>, ConnectionDraft) {
        let profile = self.vault().get_connection(self.id).unwrap().unwrap();
        (Some((profile.id, profile.edit_version)), draft_of(&profile))
    }

    async fn trial(
        &self,
        saved: Option<(Uuid, u64)>,
        draft: ConnectionDraft,
        password: SecretChange,
        proxy: SecretChange,
    ) -> Result<TrialReport, ManagerError> {
        self.manager.test_connection(PROMPT, saved, draft, password, proxy).await
    }

    fn spawn_trial(&self) -> tokio::task::JoinHandle<Result<TrialReport, ManagerError>> {
        let (manager, (_, draft)) = (self.manager.clone(), self.saved());
        tokio::spawn(async move { manager.test_connection(PROMPT, None, draft, SecretChange::Keep, SecretChange::Keep).await })
    }

    fn jump_to(&self, server: &TestServer) -> Uuid {
        let mut draft = self.saved().1;
        (draft.name, draft.port) = ("jump".to_owned(), server.port());
        let jump = self.vault().create_connection(draft).unwrap().id;
        self.vault().set_connection_password(jump, Some("secret")).unwrap();
        jump
    }

    fn trust_server(&self, server: &TestServer) {
        let endpoint = Endpoint {
            host: "127.0.0.1".to_owned(),
            port: server.port(),
        };
        assert!(self.vault().trust_host_key_if_unknown(&endpoint, &server_key()).unwrap());
    }

    async fn offered_key(
        &self,
    ) -> (
        TestServer,
        watch::Sender<bool>,
        PublicKey,
        tokio::task::JoinHandle<Result<Opened, ManagerError>>,
    ) {
        let info = self.vault().generate_ed25519("k").unwrap();
        let key = PublicKey::from_openssh(&info.public_openssh).unwrap();
        let (gate, offer_gate) = watch::channel(false);
        let old = TestServer::start(ServerConfig {
            authorized_keys: vec![key.clone()],
            offer_gate: Some(offer_gate),
            ..ServerConfig::default()
        })
        .await;
        self.trust_server(&old);
        self.edit(|draft| {
            draft.port = old.port();
            draft.auth = vec![AuthRef::Key(info.id)];
        });
        let (manager, id) = (self.manager.clone(), self.id);
        let opening = tokio::spawn(async move { open(&manager, id, Mode::NonInteractive).await });
        until(|| old.methods_tried().contains(&"publickey"), "the key was never offered").await;
        (old, gate, key, opening)
    }
}

async fn until(condition: impl Fn() -> bool, what: &str) {
    let deadline = std::time::Instant::now() + WAIT;
    while !condition() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn assert_stream_echoes(stream: &mut StreamChannel) {
    timeout(WAIT, stream.write_all(b"ping")).await.unwrap().unwrap();
    let mut got = [0; 4];
    timeout(WAIT, stream.read_exact(&mut got)).await.unwrap().unwrap();
    assert_eq!(&got, b"ping");
}

async fn open(manager: &ConnectionManager, id: Uuid, mode: Mode) -> Result<Opened, ManagerError> {
    let (events, received) = unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = events.send(event);
    });
    let opening = manager.open_channel(id, mode, ChannelOwner::Terminal(Uuid::nil()), None, None, sink);
    let channel = timeout(WAIT, opening).await.expect("opening the terminal channel timed out")?;
    Ok((channel, received))
}

async fn assert_echoes((channel, events): &mut Opened) {
    channel.write(b"ping").await.unwrap();
    let mut got = Vec::new();
    while got.len() < 4 {
        match timeout(WAIT, events.recv()).await.unwrap().unwrap() {
            ChannelEvent::Data(bytes) => got.extend_from_slice(&bytes),
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(got, b"ping");
}

pub(in crate::ssh) fn pooled(manager: &ConnectionManager) -> Arc<Entry> {
    let state = manager.state.lock().unwrap();
    assert_eq!(state.pool.len(), 1);
    state.pool.values().next().unwrap().clone()
}

pub(crate) fn line(manager: &ConnectionManager) -> Line {
    let state = manager.state.lock().unwrap();
    assert_eq!(state.lines.len(), 1);
    Line(*state.lines.keys().next().unwrap())
}

fn host_key_state<T>(result: Result<T, ManagerError>) -> (TrustState, String) {
    match result {
        Err(ManagerError::HostKey { state, fingerprint, .. }) => (state, fingerprint),
        Err(other) => panic!("expected HostKey, got {other:?}"),
        Ok(_) => panic!("expected HostKey, got a channel"),
    }
}

async fn password_env() -> Env {
    let env = env(Prompts::default()).await;
    env.store_password(Some("secret"));
    env
}

async fn waiting_for_password() -> Env {
    env(Prompts {
        hang_password: true,
        ..Prompts::default()
    })
    .await
}

async fn prompting_env() -> Env {
    let env = env(Prompts {
        password: Some("secret".to_owned()),
        ..Prompts::default()
    })
    .await;
    env.trust();
    env
}

async fn assert_locked(env: &Env) {
    assert!(env.manager.is_locked());
    for mode in [Mode::Interactive, Mode::NonInteractive] {
        assert!(matches!(env.open(mode).await, Err(ManagerError::Locked)));
    }
    assert_eq!(env.server.open_connections(), 0);
    assert!(env.server.attempts().is_empty());
    assert_eq!(env.prompts.calls(), 0);
}

async fn trusted_env() -> Env {
    let env = env(Prompts::default()).await;
    env.trust();
    env.store_password(Some("secret"));
    env
}

#[tokio::test(flavor = "multi_thread")]
async fn reuse_depends_on_revision_and_old_channels_survive_edits() {
    let env = trusted_env().await;
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let mut second = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.open_connections(), 1);
    assert_echoes(&mut first).await;
    assert_echoes(&mut second).await;
    second.0.close().await;
    env.edit(|draft| draft.user = "v".to_owned());
    let mut new = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.open_connections(), 2);
    assert_echoes(&mut first).await;
    assert_echoes(&mut new).await;
    first.0.close().await;
    new.0.close().await;
}

pub(crate) fn interrupt_root_change(v: &mut Vault) {
    let reader = rusqlite::Connection::open(v.store.conn.path().unwrap()).unwrap();
    reader.execute_batch("BEGIN; SELECT * FROM meta").unwrap();
    let chain = v.keychain();
    let root = RootKey::from_bytes([19; 32]);
    let p = chain.prepare_root(&chain.unlock(Unlock::Stored).unwrap(), &root, None).unwrap();
    assert!(matches!(v.change_root(&root, &p), Err(VaultError::RootChangeInterrupted)));
}

#[tokio::test]
async fn interrupted_root_change_refuses_remote_admission() {
    let (tmp, v) = crate::testing::vault();
    let vault = Arc::new(Mutex::new(v));
    let manager = manager(&vault, &tmp, &Arc::new(Prompts::default()));
    interrupt_root_change(&mut vault.lock().unwrap());
    let refused = manager.commit(|| ());
    assert!(matches!(
        refused,
        Err(ManagerError::Profile(ConnectionError::Vault(VaultError::RootChangeInterrupted)))
    ));
    assert!(matches!(
        manager.held(Line(0)).await,
        Err(ManagerError::Profile(ConnectionError::Vault(VaultError::RootChangeInterrupted)))
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn route_takes_keepalive_and_forwarded_agent_from_target() {
    let env = env(Prompts::default()).await;
    let jump = env.add_jump(vec![]);
    let keepalive = |id: Uuid, seconds: u16| {
        let vault = env.vault();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.options.keepalive = seconds;
        vault.update_connection(id, draft).unwrap();
    };
    keepalive(jump, 60);
    keepalive(env.id, 30);
    let route = resolve(&env.vault(), env.id).unwrap();
    assert_eq!(route.hops.len(), 2);
    assert_eq!(route.keepalive, Some(Duration::from_secs(30)));
    assert_eq!(env.manager.spec(&route).timeouts.keepalive, route.keepalive);
    keepalive(env.id, 0);
    let route = resolve(&env.vault(), env.id).unwrap();
    assert_eq!(route.keepalive, None);
    assert_eq!(env.manager.spec(&route).timeouts.keepalive, None);

    let set = |id: Uuid, forward_agent: bool, auth: Vec<AuthRef>| {
        let vault = env.vault();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.options.forward_agent = forward_agent;
        draft.auth = auth;
        vault.update_connection(id, draft).unwrap();
    };
    let agent = || resolve(&env.vault(), env.id).unwrap().agent;
    let (first, second) = (PathBuf::from("/tmp/first.sock"), PathBuf::from("/tmp/second.sock"));
    set(jump, true, vec![AuthRef::AgentPath(PathBuf::from("/tmp/jump.sock"))]);
    set(env.id, false, vec![AuthRef::AgentPath(first.clone())]);
    assert_eq!(agent(), None);
    set(env.id, true, vec![AuthRef::Password]);
    assert_eq!(agent(), Some(AgentSource::Env));
    set(
        env.id,
        true,
        vec![AuthRef::Password, AuthRef::Agent, AuthRef::AgentPath(first.clone()), AuthRef::AgentPath(second)],
    );
    assert_eq!(agent(), Some(AgentSource::Path(first.clone())));
    set(jump, false, vec![AuthRef::Password]);
    assert_eq!(agent(), Some(AgentSource::Path(first)));
    let route = resolve(&env.vault(), env.id).unwrap();
    assert_eq!(env.manager.spec(&route).agent, route.agent);
    assert_eq!(env.manager.probe_spec(&route).agent, None);
}

#[cfg(unix)]
#[tokio::test]
async fn unattended_refuses_agent_identity() {
    let (data, vault) = crate::testing::vault();
    let socket = data.path().join("agent");
    let info = vault.generate_ed25519("agent").unwrap();
    let key = vault.private_key(info.id).unwrap();
    let config = ServerConfig {
        authorized_keys: vec![key.public_key().clone()],
        ..Default::default()
    };
    let _agent = rokan_ssh_testkit::TestAgent::start(&socket, &[key]).await;
    let env = env_in(config, Prompts::default(), data, vault).await;
    env.trust();
    env.edit(|draft| draft.auth = vec![AuthRef::AgentPath(socket)]);
    assert!(matches!(
        env.open(Mode::Unattended).await,
        Err(ManagerError::Connect(ConnectError::Auth {
            hop: 0,
            error: AuthError::InteractionRequired
        }))
    ));
    assert!(!env.server.methods_tried().contains(&"publickey"));
    assert_eq!(env.prompts.calls(), 0);
    env.edit(|draft| draft.auth.push(AuthRef::Password));
    env.store_password(Some("secret"));
    let _opened = env.open(Mode::Unattended).await.unwrap();
    assert!(!env.server.methods_tried().contains(&"publickey"));
}

#[tokio::test]
async fn unattended_never_forwards_agent() {
    let env = trusted_env().await;
    env.edit(|draft| draft.options.forward_agent = true);
    let terminal = |mode| {
        let pty = PtyRequest {
            term: "xterm-256color".into(),
            cols: 80,
            rows: 24,
            width_px: 0,
            height_px: 0,
            utf8: true,
        };
        env.manager
            .open_channel(env.id, mode, ChannelOwner::Terminal(Uuid::nil()), Some(pty), None, Box::new(|_| {}))
    };
    let _fresh = terminal(Mode::Unattended).await.unwrap();
    let _forwarded = terminal(Mode::NonInteractive).await.unwrap();
    let _pooled = terminal(Mode::Unattended).await.unwrap();
    assert_eq!(env.server.accepted_connections(), 2);
    assert_eq!(
        env.server.requests(),
        [
            vec!["pty-req", "shell"],
            vec!["pty-req", "auth-agent-req@openssh.com", "shell"],
            vec!["pty-req", "shell"],
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn disabling_agent_forwarding_applies_to_the_next_transport() {
    let env = trusted_env().await;
    env.edit(|draft| draft.options.forward_agent = true);
    let pty = PtyRequest {
        term: "xterm-256color".to_owned(),
        cols: 80,
        rows: 24,
        width_px: 0,
        height_px: 0,
        utf8: true,
    };
    let (env, pty) = (&env, &pty);
    let terminal = || async move {
        let owner = ChannelOwner::Terminal(Uuid::nil());
        let sink = Box::new(|_: ChannelEvent| {});
        env.manager
            .open_channel(env.id, Mode::NonInteractive, owner, Some(pty.clone()), None, sink)
            .await
            .unwrap()
    };
    let _forwarding = terminal().await;
    env.edit(|draft| draft.options.forward_agent = false);
    let _plain = terminal().await;
    assert_eq!(env.server.open_connections(), 2);
    assert_eq!(
        env.server.requests(),
        [vec!["pty-req", "auth-agent-req@openssh.com", "shell"], vec!["pty-req", "shell"]]
    );
    let refused = Solicited::Rejected("AdministrativelyProhibited".to_owned());
    assert_eq!(env.server.open_agent().await.err(), Some(refused));
}

#[tokio::test(flavor = "multi_thread")]
async fn trust_change_breaks_reuse() {
    let env = trusted_env().await;
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let entry = pooled(&env.manager);
    assert_eq!(env.server.session_opens(), 1);
    env.vault().replace_host_key(&env.endpoint(), &other_key()).unwrap();
    let (state, _) = host_key_state(env.open(Mode::Interactive).await);
    assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");
    assert_eq!(env.server.session_opens(), 1);
    assert_eq!(entry.transport.channel_count(), 1);
    until(|| env.server.open_connections() <= 1, "the refused dial kept its connection").await;
    assert!(env.manager.state.lock().unwrap().pool.is_empty());
    assert_echoes(&mut first).await;
    first.0.close().await;
}

async fn revoked_after_dial(same_length_same_mtime: bool) {
    let env = trusted_env().await;
    let revoked = env.known_hosts_line("@revoked ", &server_key());
    let comment = format!("#{}", "x".repeat(revoked.len() - 1));
    env.write_known_hosts(&format!("{comment}\n"));
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    if same_length_same_mtime {
        let modified = fs::metadata(env.known_hosts()).unwrap().modified().unwrap();
        fs::write(env.known_hosts(), format!("{revoked}\n")).unwrap();
        File::options()
            .write(true)
            .open(env.known_hosts())
            .unwrap()
            .set_times(FileTimes::new().set_modified(modified))
            .unwrap();
        let after = fs::metadata(env.known_hosts()).unwrap();
        assert_eq!((after.len(), after.modified().unwrap()), ((comment.len() + 1) as u64, modified));
    } else {
        let mut file = OpenOptions::new().append(true).open(env.known_hosts()).unwrap();
        writeln!(file, "{revoked}").unwrap();
    }
    let (state, _) = host_key_state(env.open(Mode::Interactive).await);
    assert_eq!(state, TrustState::Revoked);
    assert_echoes(&mut first).await;
    first.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_after_dial_blocks_new_channel() {
    revoked_after_dial(false).await;
    revoked_after_dial(true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trust_changes_during_confirmation_override_acceptance() {
    for revoked in [true, false] {
        let env = password_env().await;
        if revoked {
            let (home, revoked) = (env.home.path().to_owned(), env.known_hosts_line("@revoked ", &server_key()));
            *env.prompts.on_confirm.lock().unwrap() = Some(Box::new(move || {
                fs::create_dir_all(home.join(".ssh")).unwrap();
                fs::write(home.join(".ssh/known_hosts"), format!("{revoked}\n")).unwrap();
            }));
        } else {
            let (vault, endpoint) = (env.vault.clone(), env.endpoint());
            *env.prompts.on_confirm.lock().unwrap() = Some(Box::new(move || {
                assert!(vault.lock().unwrap().trust_host_key_if_unknown(&endpoint, &other_key()).unwrap());
            }));
        }
        let (state, _) = host_key_state(env.open(Mode::Interactive).await);
        if revoked {
            assert_eq!(state, TrustState::Revoked);
            assert!(env.trusted().is_empty());
        } else {
            assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");
            assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 1);
            assert_eq!(env.trusted(), [other_key().key_data().clone()]);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn explicit_trust_for_cert_authority() {
    let env = password_env().await;
    let ca = ed25519_key(0xCA).public_key().clone();
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("@cert-authority ", &ca)));
    let (state, _) = host_key_state(env.open(Mode::Interactive).await);
    assert_eq!(state, TrustState::Undecidable(Undecidable::CertAuthorityOnly));
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 0);
    env.manager.trust_host_key(env.id, &env.endpoint(), &server_key()).await.unwrap();
    let mut opened = env.open(Mode::NonInteractive).await.unwrap();
    assert_echoes(&mut opened).await;
    opened.0.close().await;

    fs::remove_file(env.known_hosts()).unwrap();
    match env.manager.trust_host_key(env.id, &env.endpoint(), &other_key()).await {
        Err(ManagerError::HostKey { state, key, revision, .. }) => {
            assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");
            assert_eq!((key.key_data(), revision), (other_key().key_data(), 1));
        }
        other => panic!("expected HostKey, got {other:?}"),
    }
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);
}

fn assert_hidden(error: &ManagerError, secret: &str) {
    assert!(matches!(error, ManagerError::Connect(_) | ManagerError::Login(_)), "{error:?}");
    assert!(!error.to_string().contains(secret), "{error}");
    assert!(!format!("{error:?}").contains(secret), "{error:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_not_in_errors() {
    let env = env(Prompts::default()).await;
    env.trust();

    env.store_password(Some("wrong-pw-5Z"));
    let error = env.open(Mode::NonInteractive).await.err().unwrap();
    assert_hidden(&error, "wrong-pw-5Z");

    let proxy = HttpProxy::start(HttpReply::Refuse {
        status: 407,
        body: "proxy authentication required".to_owned(),
    })
    .await;
    env.edit(|draft| {
        draft.proxy = Some(ProxyConfig {
            kind: ProxyKind::Http,
            host: "127.0.0.1".to_owned(),
            port: proxy.port(),
            user: Some("pu".to_owned()),
        })
    });
    env.vault().set_proxy_password(env.id, Some("proxy-pw-7Q")).unwrap();
    let error = env.open(Mode::NonInteractive).await.err().unwrap();
    assert!(matches!(error, ManagerError::Connect(ConnectError::Proxy { .. })), "{error:?}");
    assert_hidden(&error, "proxy-pw-7Q");
    assert_eq!(proxy.requests().len(), 1);

    let key = env.vault().generate_ed25519("k").unwrap().id;
    let pem = env.vault().private_key(key).unwrap().to_openssh(ssh_key::LineEnding::LF).unwrap();
    let fragment = pem.lines().nth(1).unwrap().to_owned();
    let broken = &pem[..pem.len() / 2];
    let sealed = env.vault().seal_secret(RECORD_KEY, &key.to_string(), FIELD_PRIVATE, broken.as_bytes()).unwrap();
    env.vault().store.put_secret(RECORD_KEY, &key.to_string(), FIELD_PRIVATE, &sealed).unwrap();
    env.edit(|draft| {
        draft.proxy = None;
        draft.auth = vec![AuthRef::Key(key)];
    });
    let error = env.open(Mode::NonInteractive).await.err().unwrap();
    assert!(
        matches!(
            &error,
            ManagerError::Login(login) if matches!(login.cause, ConnectError::Auth { error: AuthError::Exhausted { .. }, .. })
        ),
        "{error:?}"
    );
    assert_hidden(&error, &fragment);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_interactive_open_confirms_and_stores_an_unknown_key() {
    let env = password_env().await;
    let (state, fingerprint) = host_key_state(env.open(Mode::NonInteractive).await);
    assert_eq!(state, TrustState::Unknown);
    assert_eq!(fingerprint, super::fingerprint(&server_key()));
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 0);
    assert!(env.server.attempts().is_empty());

    let mut first = env.open(Mode::Interactive).await.unwrap();
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 1);
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);
    let again = manager(&env.vault, &env.home, &env.prompts);
    let mut second = open(&again, env.id, Mode::Interactive).await.unwrap();
    assert_eq!(env.server.open_connections(), 2);
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 1);
    assert_echoes(&mut first).await;
    assert_echoes(&mut second).await;
    first.0.close().await;
    second.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_and_trials_report_mismatch_without_confirming() {
    let env = password_env().await;
    assert!(env.vault().trust_host_key_if_unknown(&env.endpoint(), &other_key()).unwrap());
    for mode in [Mode::Interactive, Mode::NonInteractive] {
        let Err(ManagerError::HostKey {
            connection,
            key,
            revision,
            state: TrustState::Mismatch { known },
            fingerprint,
            ..
        }) = env.open(mode).await
        else {
            panic!("expected a HostKey mismatch");
        };
        let known: Vec<_> = known.iter().map(|k| (k.key.key_data().clone(), k.source.clone())).collect();
        assert_eq!(known, [(other_key().key_data().clone(), KeySource::Rokan)]);
        assert_eq!((connection, revision), (env.id, 1));
        assert_eq!(key.key_data(), server_key().key_data());
        assert_eq!(fingerprint, super::fingerprint(&server_key()));
    }
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 0);

    let (saved, draft) = env.saved();
    let (state, fingerprint) = host_key_state(env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await);
    assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");
    assert_eq!(fingerprint, super::fingerprint(&server_key()));
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn external_conflict_survives_replace() {
    let env = password_env().await;
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("", &other_key())));
    env.vault().replace_host_key(&env.endpoint(), &server_key()).unwrap();
    let (state, _) = host_key_state(env.open(Mode::Interactive).await);
    let TrustState::Mismatch { known } = state else {
        panic!("expected Mismatch, got {state:?}");
    };
    let from_file = KnownKey {
        key: other_key(),
        source: KeySource::OpenSsh(env.known_hosts()),
    };
    assert!(
        known
            .iter()
            .any(|k| k.source == from_file.source && k.key.key_data() == from_file.key.key_data()),
        "{known:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_interactive_open_prompts_for_a_missing_password() {
    let env = prompting_env().await;
    let error = env.open(Mode::NonInteractive).await.err().unwrap();
    assert!(
        matches!(
            error,
            ManagerError::Connect(ConnectError::Auth {
                hop: 0,
                error: AuthError::InteractionRequired
            })
        ),
        "{error:?}"
    );
    assert_eq!(env.prompts.calls(), 0);

    let mut opened = env.open(Mode::Interactive).await.unwrap();
    assert_eq!(env.prompts.passwords.load(Ordering::SeqCst), 1);
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_blocks_dial_and_preserves_a_stored_password_session() {
    let env = waiting_for_password().await;
    env.store_password(Some("secret"));
    env.manager.set_locked(true);
    assert_locked(&env).await;

    env.manager.set_locked(false);
    env.trust();
    let mut first = env.open(Mode::Interactive).await.unwrap();
    assert_eq!(env.prompts.passwords.load(Ordering::SeqCst), 0);
    assert_echoes(&mut first).await;
    env.edit(|draft| draft.user = "v".to_owned());
    env.store_password(None);
    let (manager, id) = (env.manager.clone(), env.id);
    let dial = tokio::spawn(async move { open(&manager, id, Mode::Interactive).await });
    timeout(WAIT, env.prompts.password_asked.notified()).await.unwrap();
    env.manager.set_locked(true);
    let result = timeout(Duration::from_millis(100), dial).await.unwrap().unwrap();
    assert!(matches!(result, Err(ManagerError::Locked)));
    assert_echoes(&mut first).await;
    first.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_starts_a_locked_manager() {
    let data = tempfile::tempdir().unwrap();
    let keys: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
    let open = || match Vault::open(DataDir::open(data.path()).unwrap(), keys.clone()).unwrap() {
        OpenOutcome::Ready(vault) => vault,
        other => panic!("expected Ready, got {other:?}"),
    };
    let keychain = open().keychain();
    keychain.protect(&keychain.unlock(Unlock::Stored).unwrap(), Some((b"pw", TEST_PARAMS))).unwrap();
    let vault = open();
    assert!(vault.is_locked());
    let env = env_in(ServerConfig::default(), Prompts::answering("secret"), data, vault).await;
    assert_locked(&env).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_and_unlock_vault() {
    let env = env(Prompts::default()).await;
    let root = env.vault().keychain().unlock(Unlock::Stored).unwrap().root().clone();
    assert!(!env.manager.is_locked());
    env.manager.lock_vault();
    assert!(env.manager.is_locked());
    assert!(env.vault().is_locked());
    assert!(matches!(
        env.manager.unlock_vault(&RootKey::from_bytes([9; 32])),
        Err(VaultError::Recovery(RecoveryError::OtherVault))
    ));
    assert!(env.manager.is_locked());
    assert!(env.vault().is_locked());
    env.manager.unlock_vault(&root).unwrap();
    assert!(!env.manager.is_locked());
    assert!(!env.vault().is_locked());
    env.store_password(Some("secret"));
    assert_eq!(env.vault().connection_password(env.id).unwrap().as_deref().map(String::as_str), Some("secret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn single_flight_dial() {
    let env = trusted_env().await;
    let opens: Vec<_> = (0..5)
        .map(|_| {
            let (manager, id) = (env.manager.clone(), env.id);
            tokio::spawn(async move { open(&manager, id, Mode::NonInteractive).await })
        })
        .collect();
    let mut channels = Vec::new();
    for open in opens {
        channels.push(open.await.unwrap().unwrap());
    }
    assert_eq!(env.server.open_connections(), 1);
    for channel in &mut channels {
        assert_echoes(channel).await;
        channel.0.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_waits_out_vault_reads() {
    let env = trusted_env().await;
    let key = env.vault().generate_ed25519("k").unwrap().id;
    env.vault().set_proxy_password(env.id, Some("proxy-pw")).unwrap();
    let policy = Arc::new(env.policy());
    for callback in 0..3 {
        env.manager.set_locked(false);
        let (held_tx, held) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let vault = env.vault.clone();
        let holder = std::thread::spawn(move || {
            let _guard = vault.lock().unwrap();
            held_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        held.recv().unwrap();
        let (policy, endpoint) = (policy.clone(), env.endpoint());
        let read = tokio::spawn(async move {
            match callback {
                0 => policy.password(0, &endpoint, "u").await.map(drop),
                1 => policy.private_key(0, key).await.map(drop),
                _ => policy.proxy_password().await.map(drop),
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let manager = env.manager.clone();
        let locking = tokio::task::spawn_blocking(move || manager.set_locked(true));
        while !env.manager.is_locked() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        release.send(()).unwrap();
        holder.join().unwrap();
        assert_eq!(timeout(WAIT, read).await.unwrap().unwrap(), Err(AuthError::Locked), "callback {callback}");
        timeout(WAIT, locking).await.unwrap().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_or_edit_after_key_offer_withholds_the_signature() {
    for lock in [false, true] {
        let env = env(Prompts::default()).await;
        let (old, gate, key, opening) = env.offered_key().await;
        let replacement = if lock {
            env.manager.set_locked(true);
            None
        } else {
            let new = TestServer::start(ServerConfig {
                authorized_keys: vec![key],
                ..ServerConfig::default()
            })
            .await;
            env.trust_server(&new);
            env.edit(|draft| draft.port = new.port());
            Some(new)
        };
        gate.send(true).unwrap();
        let result = timeout(WAIT, opening).await.unwrap().unwrap();

        until(|| old.open_connections() == 0, "the old server kept its connection").await;
        assert_eq!(old.signed_logins(), 0, "locked={lock}");
        if let Some(new) = replacement {
            let mut opened = result.unwrap();
            assert_eq!(new.signed_logins(), 1);
            assert_echoes(&mut opened).await;
            opened.0.close().await;
        } else {
            assert!(matches!(result, Err(ManagerError::Locked)), "{:?}", result.err());
        }
    }
}

#[tokio::test]
async fn vault_waits_stay_off_the_executor() {
    let env = trusted_env().await;
    let profile = env.vault().get_connection(env.id).unwrap().unwrap();
    let policy = Arc::new(env.policy());
    for op in 0..5 {
        let (held_tx, held) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let vault = env.vault.clone();
        let holder = std::thread::spawn(move || {
            let _guard = vault.lock().unwrap();
            held_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_millis(400));
        });
        held.recv().unwrap();
        let (manager, policy, id, endpoint, key) = (env.manager.clone(), policy.clone(), env.id, env.endpoint(), server_key());
        let revision = profile.revision;
        let work = tokio::spawn(async move {
            match op {
                0 => drop(
                    manager
                        .open_channel(id, Mode::NonInteractive, ChannelOwner::Command(Uuid::nil()), None, None, Box::new(|_| {}))
                        .await,
                ),
                1 => drop(manager.resolve_host_key(id, revision, &endpoint, &key, TrustKind::Unknown, &[]).await),
                2 => drop(manager.trust_host_key(id, &endpoint, &key).await),
                3 => drop(policy.password(0, &endpoint, "u").await),
                _ => drop(policy.verify_host_key(0, &endpoint, &key).await),
            }
        });
        let started = std::time::Instant::now();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let waited = started.elapsed();
        let _ = release.send(());
        holder.join().unwrap();
        timeout(WAIT, work).await.unwrap().unwrap();
        assert!(waited < Duration::from_millis(200), "op {op} blocked the executor for {waited:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn explicit_trust_keeps_other_type() {
    let env = password_env().await;
    let rsa = rokan_ssh_testkit::rsa_key().public_key().clone();
    assert!(env.vault().trust_host_key_if_unknown(&env.endpoint(), &rsa).unwrap());
    let ca = ed25519_key(0xCA).public_key().clone();
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("@cert-authority ", &ca)));
    let (state, _) = host_key_state(env.open(Mode::Interactive).await);
    assert_eq!(state, TrustState::Undecidable(Undecidable::CertAuthorityOnly));
    env.manager.trust_host_key(env.id, &env.endpoint(), &server_key()).await.unwrap();
    assert_eq!(env.trusted(), [rsa.key_data().clone(), server_key().key_data().clone()]);
    let mut opened = env.open(Mode::NonInteractive).await.unwrap();
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn profile_edit_before_commit_redecides() {
    let env = trusted_env().await;
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let revoked = env.home.path().join("revoked_hosts");
    fs::write(&revoked, format!("{}\n", env.known_hosts_line("@revoked ", &server_key()))).unwrap();
    let (vault, id) = (env.vault.clone(), env.id);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.known_hosts = Some(vec![revoked]);
        vault.update_connection(id, draft).unwrap();
    }));
    let (state, _) = host_key_state(env.open(Mode::NonInteractive).await);
    assert_eq!(state, TrustState::Revoked);
    assert_eq!(env.server.session_opens(), 1);
    assert_echoes(&mut first).await;
    first.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pinned_open_refuses_changed_route() {
    let env = trusted_env().await;
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let pinned = env.manager.route(env.id).await.unwrap().key;
    let open_pinned = || {
        let sink = Box::new(|_| {});
        env.manager.open_channel_pinned(
            env.id,
            &pinned,
            Mode::NonInteractive,
            ChannelOwner::Command(Uuid::nil()),
            Some("true".to_owned()),
            sink,
        )
    };
    open_pinned().await.unwrap().close().await;
    let (vault, id) = (env.vault.clone(), env.id);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.user = "v".to_owned();
        vault.update_connection(id, draft).unwrap();
    }));
    let changed = |result: Result<SessionChannel, ManagerError>| matches!(result, Err(ManagerError::Profile(ConnectionError::RouteChanged)));
    assert!(changed(open_pinned().await));
    assert!(changed(open_pinned().await));
    assert_eq!((env.server.open_connections(), env.server.session_opens()), (1, 2));
    assert_echoes(&mut first).await;
    first.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_obeys_lock_and_reports_host_key() {
    let env = env(Prompts::default()).await;
    let key = env.vault().generate_ed25519("k").unwrap().id;
    let route = env.manager.route(env.id).await.unwrap();
    env.manager.set_locked(true);
    assert!(matches!(env.manager.probe(&route, Mode::Interactive, key).await, Err(ManagerError::Locked)));
    assert_eq!((env.server.open_connections(), env.prompts.calls()), (0, 0));
    env.manager.set_locked(false);

    let (state, _) = match env.manager.probe(&route, Mode::NonInteractive, key).await {
        Err(ManagerError::HostKey { state, fingerprint, .. }) => (state, fingerprint),
        other => panic!("expected HostKey, got {other:?}"),
    };
    assert_eq!(state, TrustState::Unknown);

    let manager = Arc::downgrade(&env.manager);
    *env.prompts.on_confirm.lock().unwrap() = Some(Box::new(move || manager.upgrade().unwrap().set_locked(true)));
    let probed = timeout(WAIT, env.manager.probe(&route, Mode::Interactive, key)).await.unwrap();
    assert!(matches!(probed, Err(ManagerError::Locked)), "{probed:?}");
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 1);
    assert!(env.manager.state.lock().unwrap().probes.is_empty());
}

fn accepted_key() -> ssh_key::PrivateKey {
    ed25519_key(0x11)
}

async fn recheck_env(config: ServerConfig) -> (Env, KeyInfo) {
    let env = env_on(
        ServerConfig {
            authorized_keys: vec![accepted_key().public_key().clone()],
            ..config
        },
        Prompts::default(),
    )
    .await;
    env.trust();
    let openssh = accepted_key().to_openssh(ssh_key::LineEnding::LF).unwrap();
    let key = env.vault().import_private_key("accepted", &openssh, None).unwrap();
    (env, key)
}

impl Env {
    fn pending(&self, key: &KeyInfo, n: u128) -> Deployment {
        let revision = self.vault().get_connection(self.id).unwrap().unwrap().revision;
        let record = Deployment {
            id: Uuid::from_u128(n),
            connection: self.id,
            key: key.id,
            fingerprint: key.fingerprint.clone(),
            target: self.endpoint(),
            user: "u".to_owned(),
            revision,
            write: WriteStatus::Written,
            verify: VerifyStatus::Pending,
            updated_at: 0,
            line: None,
            revoke: None,
        };
        self.vault().record_deployment(&record, None).unwrap();
        record
    }

    fn stored(&self, record: &Deployment) -> Deployment {
        let records = self.vault().deployments_for_connection(self.id).unwrap();
        records.into_iter().find(|d| d.id == record.id).unwrap()
    }

    async fn recheck(&self, record: &Deployment) -> Result<Deployment, ManagerError> {
        timeout(WAIT, self.manager.recheck(self.id, record.id, record.clone())).await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recheck_verifies_and_promotes_when_revision_matches() {
    let (env, key) = recheck_env(ServerConfig::default()).await;
    let first = env.pending(&key, 1);
    let second = env.pending(&key, 2);
    let revision = first.revision;

    let verified = env.recheck(&first).await.unwrap();
    assert_eq!((verified.id, verified.verify), (first.id, VerifyStatus::Verified));
    assert_eq!(env.stored(&first), verified);
    let profile = env.vault().get_connection(env.id).unwrap().unwrap();
    assert_eq!((profile.auth[0].clone(), profile.revision), (AuthRef::Key(key.id), revision + 1));

    assert!(matches!(env.recheck(&second).await, Err(ManagerError::DeploymentChanged)));
    assert_eq!(env.stored(&second), second);
    assert_eq!(env.prompts.calls(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn recheck_marks_rejected_only_on_real_rejection() {
    let (env, _) = recheck_env(ServerConfig::default()).await;
    let key = env.vault().generate_ed25519("other").unwrap();
    let record = env.pending(&key, 1);
    let rejected = env.recheck(&record).await.unwrap();
    assert_eq!((rejected.write, rejected.verify), (WriteStatus::Written, VerifyStatus::Rejected));
    assert_eq!(env.stored(&record), rejected);
    assert_eq!(env.server.signed_logins(), 0);
    let profile = env.vault().get_connection(env.id).unwrap().unwrap();
    assert_eq!((profile.auth.as_slice(), profile.revision), ([AuthRef::Password].as_slice(), record.revision));
    assert!(matches!(env.recheck(&record).await, Err(ManagerError::DeploymentChanged)));
    assert_eq!(env.prompts.calls(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn recheck_keeps_pending_on_interaction_lock_route_and_disconnect() {
    let (env, key) = recheck_env(ServerConfig::default()).await;

    let record = env.pending(&key, 1);
    env.manager.set_locked(true);
    assert!(matches!(env.recheck(&record).await, Err(ManagerError::Locked)));
    env.manager.set_locked(false);
    assert_eq!((env.stored(&record), env.server.open_connections()), (record.clone(), 0));

    let stale = env.pending(&key, 2);
    env.edit(|draft| draft.options.keepalive += 1);
    assert!(matches!(env.recheck(&stale).await, Err(ManagerError::DeploymentChanged)));
    let other = Deployment {
        fingerprint: "SHA256:other".to_owned(),
        ..env.pending(&key, 3)
    };
    env.vault().record_deployment(&other, Some((other.write, other.verify))).unwrap();
    assert!(matches!(env.recheck(&other).await, Err(ManagerError::DeploymentChanged)));
    assert_eq!((env.stored(&stale), env.stored(&other)), (stale.clone(), other.clone()));

    env.add_jump(vec![]);
    let behind_jump = env.pending(&key, 4);
    let needs_password = env.recheck(&behind_jump).await;
    assert!(needs_password.is_err(), "{needs_password:?}");
    assert_eq!(env.stored(&behind_jump), behind_jump);

    env.edit(|draft| draft.jump = vec![]);
    env.vault().remove_host_key(&env.endpoint(), &server_key()).unwrap();
    let unknown_host = env.pending(&key, 5);
    assert!(matches!(env.recheck(&unknown_host).await, Err(ManagerError::HostKey { .. })));
    assert_eq!(env.stored(&unknown_host), unknown_host);
    assert_eq!(env.prompts.calls(), 0);

    let (dropping, key) = recheck_env(ServerConfig {
        drop_after_signature: true,
        ..ServerConfig::default()
    })
    .await;
    let record = dropping.pending(&key, 1);
    let dropped = dropping.recheck(&record).await;
    assert!(matches!(dropped, Err(ManagerError::Connect(_))), "{dropped:?}");
    assert_eq!(dropping.stored(&record), record);
    assert_eq!(dropping.prompts.calls(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn recheck_stores_nothing_after_a_lock_or_shutdown_once_the_probe_returned() {
    let stops: [fn(&ConnectionManager); 3] = [
        ConnectionManager::lock_vault,
        |manager| manager.set_locked(true),
        |manager| {
            manager.set_locked(true);
            manager.set_locked(false);
        },
    ];
    for stop in stops {
        let (env, key) = recheck_env(ServerConfig::default()).await;
        let record = env.pending(&key, 1);
        let manager = Arc::downgrade(&env.manager);
        *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || stop(&manager.upgrade().unwrap())));
        let rechecked = env.recheck(&record).await;
        assert!(matches!(rechecked, Err(ManagerError::Locked)), "{rechecked:?}");
        assert!(env.manager.before_commit.lock().unwrap().is_none());
        assert_eq!(env.stored(&record), record);
        let profile = env.vault().get_connection(env.id).unwrap().unwrap();
        assert_eq!((profile.auth.as_slice(), profile.revision), ([AuthRef::Password].as_slice(), record.revision));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recheck_passes_on_no_banner() {
    let (env, key) = recheck_env(ServerConfig {
        banner: Some("welcome".to_owned()),
        ..ServerConfig::default()
    })
    .await;
    let record = env.pending(&key, 1);
    assert_eq!(env.recheck(&record).await.unwrap().verify, VerifyStatus::Verified);
    assert!(env.prompts.prompted("banner").is_empty());
    let route = env.manager.route(env.id).await.unwrap();
    assert_eq!(env.manager.probe(&route, Mode::Interactive, key.id).await.unwrap(), KeyProbe::Accepted);
    assert_eq!(env.prompts.prompted("banner"), [env.id]);
}

#[tokio::test(flavor = "multi_thread")]
async fn dial_panic_reports_failure() {
    let env = env(Prompts {
        password: Some("secret".to_owned()),
        panic_first_password: true,
        ..Prompts::default()
    })
    .await;
    env.trust();
    let error = env.open(Mode::Interactive).await.err().unwrap();
    assert!(matches!(error, ManagerError::Connect(ConnectError::Protocol { .. })), "{error:?}");
    assert!(env.manager.state.lock().unwrap().dials.is_empty());
    let mut opened = env.open(Mode::Interactive).await.unwrap();
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_during_confirm_keeps_new_password_from_old_server() {
    let env = env(Prompts::default()).await;
    let new = TestServer::start(ServerConfig::default()).await;
    env.store_password(Some("old-pw"));
    let (vault, id, port) = (env.vault.clone(), env.id, new.port());
    *env.prompts.on_confirm.lock().unwrap() = Some(Box::new(move || {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.port = port;
        vault.update_connection(id, draft).unwrap();
        vault.set_connection_password(id, Some("secret")).unwrap();
    }));
    let mut opened = env.open(Mode::Interactive).await.unwrap();
    assert!(env.server.attempts().is_empty(), "{:?}", env.server.attempts());
    assert!(env.trusted().is_empty());
    assert_eq!(new.methods_tried(), ["none", "password"]);
    assert_eq!(env.prompts.confirms.load(Ordering::SeqCst), 2);
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_during_password_prompt_drops_the_answer() {
    let env = prompting_env().await;
    let (vault, id) = (env.vault.clone(), env.id);
    *env.prompts.on_password.lock().unwrap() = Some(Box::new(move || {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.user = "v".to_owned();
        vault.update_connection(id, draft).unwrap();
    }));
    let mut opened = env.open(Mode::Interactive).await.unwrap();
    let passwords: Vec<_> = env.server.attempts().into_iter().filter(|a| a.method == "password").map(|a| a.user).collect();
    assert_eq!(passwords, ["v"]);
    assert_eq!(env.prompts.passwords.load(Ordering::SeqCst), 2);
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

fn incomplete_connection<T>(result: Result<T, ManagerError>) -> Uuid {
    match result {
        Err(ManagerError::Profile(ConnectionError::Incomplete { connection })) => connection,
        Err(other) => panic!("expected Incomplete, got {other:?}"),
        Ok(_) => panic!("expected Incomplete, got a channel"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn incomplete_connection_refused() {
    let env = trusted_env().await;
    env.edit(|draft| draft.incomplete = vec![Incomplete::MissingUser]);
    for mode in [Mode::Interactive, Mode::NonInteractive] {
        assert_eq!(incomplete_connection(env.open(mode).await), env.id);
    }
    env.edit(|draft| draft.incomplete.clear());
    let jump = env.add_jump(vec![Incomplete::NoAuthMethod]);
    for mode in [Mode::Interactive, Mode::NonInteractive] {
        assert_eq!(incomplete_connection(env.open(mode).await), jump);
    }
    assert_eq!(env.server.open_connections(), 0);
    assert!(env.server.attempts().is_empty());
    assert_eq!(env.prompts.calls(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn incomplete_during_password_prompt() {
    let env = prompting_env().await;
    let mark_on_prompt = |id: Uuid| {
        let vault = env.vault.clone();
        *env.prompts.on_password.lock().unwrap() = Some(Box::new(move || {
            let vault = vault.lock().unwrap();
            let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
            draft.incomplete = vec![Incomplete::MissingUser];
            vault.update_connection(id, draft).unwrap();
        }));
    };
    mark_on_prompt(env.id);
    assert_eq!(incomplete_connection(env.open(Mode::Interactive).await), env.id);
    env.edit(|draft| draft.incomplete.clear());
    let jump = env.add_jump(vec![]);
    mark_on_prompt(jump);
    assert_eq!(incomplete_connection(env.open(Mode::Interactive).await), jump);
    assert_eq!(env.prompts.passwords.load(Ordering::SeqCst), 2);
    let methods = env.server.methods_tried();
    assert!(!methods.contains(&"password"), "{methods:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn last_waiter_leaving_cancels_dial() {
    let env = waiting_for_password().await;
    env.trust();
    let spawn_open = || {
        let (manager, id) = (env.manager.clone(), env.id);
        tokio::spawn(async move { open(&manager, id, Mode::Interactive).await })
    };
    let (first, second) = (spawn_open(), spawn_open());
    timeout(WAIT, env.prompts.password_asked.notified()).await.unwrap();
    first.abort();
    assert!(matches!(first.await, Err(error) if error.is_cancelled()));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(env.server.open_connections(), 1);
    assert_eq!(env.manager.state.lock().unwrap().dials.len(), 1);
    second.abort();
    assert!(matches!(second.await, Err(error) if error.is_cancelled()));
    until(|| env.server.open_connections() == 0, "cancelled dial kept its connection").await;
    assert!(env.manager.state.lock().unwrap().dials.is_empty());
    env.store_password(Some("secret"));
    let mut opened = timeout(WAIT, env.open(Mode::Interactive)).await.unwrap().unwrap();
    assert_eq!(env.prompts.passwords.load(Ordering::SeqCst), 1);
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn replaced_host_key_redials_against_current_key() {
    let env = env(Prompts::default()).await;
    let relay = Relay::start(env.server.port()).await;
    env.edit(|draft| draft.port = relay.port());
    let endpoint = Endpoint {
        host: "127.0.0.1".to_owned(),
        port: relay.port(),
    };
    assert!(env.vault().trust_host_key_if_unknown(&endpoint, &server_key()).unwrap());
    env.store_password(Some("secret"));
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    env.vault().replace_host_key(&endpoint, &server_key()).unwrap();
    let mut same = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.open_connections(), 1);

    let moved = TestServer::start(ServerConfig {
        host_key: ed25519_key(0xB1),
        ..ServerConfig::default()
    })
    .await;
    relay.retarget(moved.port());
    env.vault().replace_host_key(&endpoint, &other_key()).unwrap();
    let mut fresh = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!((env.server.open_connections(), moved.open_connections()), (1, 1));
    for opened in [&mut first, &mut same, &mut fresh] {
        assert_echoes(opened).await;
        opened.0.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn trust_record_change_forces_handshake() {
    let env = trusted_env().await;
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("", &server_key())));
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let old = pooled(&env.manager);
    let mut reused = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.open_connections(), 1);
    env.vault().remove_host_key(&env.endpoint(), &server_key()).unwrap();
    let mut fresh = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.open_connections(), 2);
    assert!(!Arc::ptr_eq(&old, &pooled(&env.manager)));
    let mut again = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.open_connections(), 2);
    for opened in [&mut first, &mut reused, &mut fresh, &mut again] {
        assert_echoes(opened).await;
        opened.0.close().await;
    }
}

async fn batch_server() -> (Env, ExecAnswers) {
    let answers = ExecAnswers::new();
    let config = ServerConfig {
        exec_home: None,
        exec_answers: Some(answers.clone()),
        ..ServerConfig::default()
    };
    let env = env_on(config, Prompts::default()).await;
    env.trust();
    env.store_password(Some("secret"));
    (env, answers)
}

#[tokio::test(flavor = "multi_thread")]
async fn batch_exec_rejects_route_change_before_open() {
    use crate::ssh::CommandCapture;
    let (env, answers) = batch_server().await;
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    let (vault, id) = (env.vault.clone(), env.id);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        draft.user = "different".to_owned();
        vault.update_connection(id, draft).unwrap();
    }));
    answers.push(b"unexpected".to_vec());
    let result = env
        .manager
        .run_command(
            env.id,
            crate::ssh::Route(env.manager.route(env.id).await.unwrap().key),
            "example".into(),
            CommandCapture::default(),
            stopped,
        )
        .await;
    assert!(matches!(result, Err(ManagerError::Profile(ConnectionError::RouteChanged))));
    assert!(answers.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn batch_commands_share_transport_across_exit_truncation_and_cancellation() {
    use crate::ssh::{CommandCapture, CommandEnd};
    let (env, answers) = batch_server().await;
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    const LIMIT: usize = 1024 * 1024;
    for (command, code) in [("example", 0), ("example", 23), ("large", 0)] {
        if command == "large" {
            answers.push(vec![b'x'; LIMIT + 1]);
        } else {
            answers.later()(b"example\n".to_vec(), code);
        }
        let output = CommandCapture::default();
        let result = env
            .manager
            .run_command(
                env.id,
                crate::ssh::Route(env.manager.route(env.id).await.unwrap().key),
                command.into(),
                output.clone(),
                stopped.clone(),
            )
            .await
            .unwrap();
        assert_eq!(result, CommandEnd::Exited(Some(code)), "{command}");
        if command == "large" {
            assert_eq!(output.text().len(), LIMIT);
            assert!(output.truncated());
        } else {
            assert_eq!(output.text(), "example\n");
            assert!(!output.truncated());
        }
    }
    assert_eq!(answers.requests().len(), 3);
    for (index, end) in [CommandEnd::Stopped, CommandEnd::TimedOut].into_iter().enumerate() {
        let release = answers.hold("");
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let manager = env.manager.clone();
        let id = env.id;
        let run = tokio::spawn(async move {
            manager
                .run_command_for(
                    id,
                    crate::ssh::Route(manager.route(id).await.unwrap().key),
                    "held".into(),
                    CommandCapture::default(),
                    stopped,
                    Duration::from_secs(1),
                )
                .await
        });
        until(|| answers.requests().len() > index + 3, "no exec request").await;
        if end == CommandEnd::Stopped {
            stop.send_replace(true);
        }
        assert_eq!(run.await.unwrap().unwrap(), end);
        release();
    }
    assert_eq!(env.server.accepted_connections(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn batch_exec_failed_login_sends_no_command() {
    let (env, answers) = batch_server().await;
    env.store_password(Some("wrong"));
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    assert!(
        env.manager
            .run_command(
                env.id,
                crate::ssh::Route(env.manager.route(env.id).await.unwrap().key),
                "unused".into(),
                Default::default(),
                stopped
            )
            .await
            .is_err()
    );
    assert!(answers.requests().is_empty());
}

const UPTIME: &str = "\n==> uptime <==\n12345.67 54321.00\n\n==> end <==\n";

#[tokio::test(flavor = "multi_thread")]
async fn an_unpooled_transport_still_serves_its_collector() {
    let answers = ExecAnswers::new();
    let config = ServerConfig {
        exec_home: None,
        exec_answers: Some(answers.clone()),
        ..ServerConfig::default()
    };
    let env = env_on(config, Prompts::default()).await;
    env.trust();
    env.store_password(Some("secret"));
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let a = line(&env.manager);
    {
        let old = pooled(&env.manager);
        let mut state = env.manager.state.lock().unwrap();
        let key = state.pool.keys().next().unwrap().clone();
        forget(&mut state, &key, &old);
    }
    let mut second = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.server.accepted_connections(), 2);
    let on_a = env.manager.state.lock().unwrap().lines[&a.0].upgrade().unwrap();
    let on_b = pooled(&env.manager);
    assert_ne!(on_a.id, on_b.id);
    for round in 0..2 {
        let (a_channels, b_channels) = (on_a.transport.channel_count(), on_b.transport.channel_count());
        let release = answers.hold(UPTIME);
        let manager = env.manager.clone();
        let collecting = tokio::spawn(async move { manager.collector(a).await.map(drop) });
        until(|| answers.requests().len() == round + 1, "the collector's exec never arrived").await;
        until(|| on_a.transport.channel_count() == a_channels + 1, "the collector's exec is not on its line").await;
        assert_eq!(on_b.transport.channel_count(), b_channels);
        release();
        timeout(WAIT, collecting).await.unwrap().unwrap().unwrap();
        if round == 0 {
            assert_echoes(&mut second).await;
            second.0.close().await;
        }
    }
    assert_eq!(answers.requests().len(), 2);
    assert_eq!(env.server.accepted_connections(), 2);
    assert_echoes(&mut first).await;
    first.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_line_opens_nothing() {
    let env = trusted_env().await;
    let _opened = timeout(WAIT, env.open(Mode::NonInteractive)).await.unwrap().unwrap();
    let ended = line(&env.manager);
    timeout(WAIT, env.server.disconnect_all("bye")).await.unwrap();
    until(|| env.manager.state.lock().unwrap().lines.is_empty(), "the ended transport stayed registered").await;
    let accepted = env.server.accepted_connections();
    let collected = timeout(WAIT, env.manager.collector(ended)).await.unwrap();
    assert!(
        matches!(
            collected,
            Err(collect::CollectError::Manager(ManagerError::Channel(ChannelError::TransportLost)))
        ),
        "{:?}",
        collected.err()
    );
    assert_eq!(env.server.accepted_connections(), accepted);
    let mut again = timeout(WAIT, env.open(Mode::NonInteractive)).await.unwrap().unwrap();
    assert_eq!(env.server.accepted_connections(), accepted + 1);
    assert_echoes(&mut again).await;
    again.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_jump_hop_ends_collection() {
    let env = trusted_env().await;
    let jump_server = TestServer::start(ServerConfig::default()).await;
    env.trust_server(&jump_server);
    let jump = env.jump_to(&jump_server);
    env.edit(|draft| draft.jump = vec![jump]);
    let mut opened = env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(jump_server.forwards(), [("127.0.0.1".to_owned(), u32::from(env.server.port()))]);
    let through = line(&env.manager);
    drop(timeout(WAIT, env.manager.held(through)).await.unwrap().unwrap());
    let hop = Endpoint {
        host: "127.0.0.1".to_owned(),
        port: jump_server.port(),
    };
    env.vault().remove_host_key(&hop, &server_key()).unwrap();
    let held = timeout(WAIT, env.manager.held(through)).await.unwrap();
    assert!(matches!(held, Err(ManagerError::Channel(ChannelError::TransportLost))), "{:?}", held.err());
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

fn refused_state(result: Result<(), ManagerError>) -> TrustState {
    match result {
        Err(ManagerError::HostKey { state, .. }) => state,
        other => panic!("expected HostKey, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_host_key_rechecks() {
    let env = password_env().await;
    let revision = || env.vault().get_connection(env.id).unwrap().unwrap().revision;
    let old = super::fingerprint(&other_key());
    let resolve = |revision: u64, endpoint: Endpoint, seen: TrustKind, shown: Vec<String>| {
        let manager = env.manager.clone();
        async move { manager.resolve_host_key(env.id, revision, &endpoint, &server_key(), seen, &shown).await }
    };
    assert!(env.vault().trust_host_key_if_unknown(&env.endpoint(), &other_key()).unwrap());

    let state = refused_state(resolve(revision(), env.endpoint(), TrustKind::Mismatch, vec![]).await);
    assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");
    let state = refused_state(resolve(revision(), env.endpoint(), TrustKind::Unknown, vec![]).await);
    assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");

    let external = ed25519_key(0xB2).public_key().clone();
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("", &external)));
    let both = vec![old.clone(), super::fingerprint(&external)];
    let state = refused_state(resolve(revision(), env.endpoint(), TrustKind::Mismatch, both).await);
    assert!(
        matches!(&state, TrustState::Mismatch { known } if known.iter().any(|k| k.source != KeySource::Rokan)),
        "{state:?}"
    );

    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("@revoked ", &server_key())));
    let state = refused_state(resolve(revision(), env.endpoint(), TrustKind::Mismatch, vec![old.clone()]).await);
    assert_eq!(state, TrustState::Revoked);
    fs::remove_file(env.known_hosts()).unwrap();

    let changed = |result: Result<(), ManagerError>| {
        assert!(matches!(result, Err(ManagerError::Profile(ConnectionError::RouteChanged))), "{result:?}");
    };
    let elsewhere = Endpoint {
        port: env.server.port() + 1,
        ..env.endpoint()
    };
    changed(resolve(revision(), elsewhere, TrustKind::Mismatch, vec![old.clone()]).await);
    let before = revision();
    env.edit(|draft| draft.known_hosts = Some(vec![env.known_hosts()]));
    env.edit(|draft| draft.known_hosts = None);
    changed(resolve(before, env.endpoint(), TrustKind::Mismatch, vec![old.clone()]).await);
    assert_eq!(env.trusted(), [other_key().key_data().clone()]);

    resolve(revision(), env.endpoint(), TrustKind::Mismatch, vec![old]).await.unwrap();
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);
    let mut opened = env.open(Mode::NonInteractive).await.unwrap();
    assert_echoes(&mut opened).await;
    opened.0.close().await;

    let env = env_with_jump().await;
    let jump = env.vault().get_connection(env.id).unwrap().unwrap().jump[0];
    let (connection, revision, key, state) = match env.open(Mode::NonInteractive).await {
        Err(ManagerError::HostKey {
            connection,
            revision,
            key,
            state,
            ..
        }) => (connection, revision, key, state),
        Err(other) => panic!("expected HostKey, got {other:?}"),
        Ok(_) => panic!("expected HostKey, got a channel"),
    };
    assert_eq!((connection, state), (jump, TrustState::Unknown));
    env.manager
        .resolve_host_key(connection, revision, &env.endpoint(), &key, TrustKind::Unknown, &[])
        .await
        .unwrap();
    let mut opened = env.open(Mode::NonInteractive).await.unwrap();
    assert_echoes(&mut opened).await;
    opened.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_host_key_uses_canonical_endpoint() {
    let env = env(Prompts::default()).await;
    let mut draft = draft_of(&env.vault().get_connection(env.id).unwrap().unwrap());
    (draft.host, draft.port) = ("::1".to_owned(), 2222);
    let id = env.vault().create_connection(draft).unwrap().id;
    let canonical = Endpoint {
        host: "::1".to_owned(),
        port: 2222,
    };
    let bracketed = Endpoint {
        host: "[::1]".to_owned(),
        ..canonical.clone()
    };
    assert!(env.vault().trust_host_key_if_unknown(&canonical, &other_key()).unwrap());
    let shown = [super::fingerprint(&other_key())];
    let external = ed25519_key(0xB2).public_key().clone();
    for (line, conflicting) in [
        (format!("[::1]:2222 {}", external.to_openssh().unwrap()), true),
        (format!("@revoked [::1]:2222 {}", server_key().to_openssh().unwrap()), false),
    ] {
        env.write_known_hosts(&format!("{line}\n"));
        let state = refused_state(
            env.manager
                .resolve_host_key(id, 1, &bracketed, &server_key(), TrustKind::Mismatch, &shown)
                .await,
        );
        match conflicting {
            true => assert!(
                matches!(&state, TrustState::Mismatch { known } if known.iter().any(|k| k.source != KeySource::Rokan)),
                "{state:?}"
            ),
            false => assert_eq!(state, TrustState::Revoked),
        }
        assert_eq!(
            env.vault()
                .trusted_host_keys(&canonical)
                .unwrap()
                .iter()
                .map(|k| k.key_data().clone())
                .collect::<Vec<_>>(),
            [other_key().key_data().clone()]
        );
    }
    fs::remove_file(env.known_hosts()).unwrap();
    env.manager
        .resolve_host_key(id, 1, &bracketed, &server_key(), TrustKind::Mismatch, &shown)
        .await
        .unwrap();
    assert_eq!(env.vault().trusted_host_keys(&canonical).unwrap()[0].key_data(), server_key().key_data());
}

async fn env_with_jump() -> Env {
    let env = password_env().await;
    let jump = env.add_jump(vec![]);
    env.vault().set_connection_password(jump, Some("secret")).unwrap();
    env
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn fifo_known_hosts_unreadable() {
    let env = trusted_env().await;
    let fifo = env.home.path().join("fifo_hosts");
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    env.edit(|draft| draft.known_hosts = Some(vec![fifo.clone()]));
    let (state, _) = host_key_state(timeout(WAIT, env.open(Mode::NonInteractive)).await.unwrap());
    assert_eq!(state, TrustState::Undecidable(Undecidable::FileUnreadable(fifo.into_boxed_path())));
}

#[tokio::test(flavor = "multi_thread")]
async fn open_stream_shares_the_pooled_transport() {
    let env = trusted_env().await;
    let mut channel = env.open(Mode::NonInteractive).await.unwrap();
    let mut stream = env.stream(Mode::NonInteractive).await.unwrap();
    assert_echoes(&mut channel).await;
    assert_stream_echoes(&mut stream).await;
    let passwords = env.server.attempts().iter().filter(|a| a.method == "password").count();
    assert_eq!((passwords, env.server.open_connections()), (1, 1));
    assert_eq!(env.server.subsystems(), ["echo"]);
    channel.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_before_commit_sends_no_request() {
    let env = trusted_env().await;
    let mut first = env.open(Mode::NonInteractive).await.unwrap();
    let manager = Arc::downgrade(&env.manager);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || manager.upgrade().unwrap().set_locked(true)));
    assert!(matches!(env.stream(Mode::NonInteractive).await, Err(ManagerError::Locked)));
    assert!(env.server.subsystems().is_empty());
    assert_eq!(env.server.session_opens(), 1);
    assert_echoes(&mut first).await;
    first.0.close().await;
}

fn set(password: &str) -> SecretChange {
    SecretChange::Set(Zeroizing::new(password.to_owned()))
}

async fn only_the_control(server: &TestServer, before: usize) {
    let _control = tokio::net::TcpStream::connect(server.addr).await.unwrap();
    until(|| server.accepted_connections() > before, "the control connection was never accepted").await;
    assert_eq!(server.accepted_connections(), before + 1);
}

fn cancelled_auth(result: &Result<TrialReport, ManagerError>, hop: usize) -> bool {
    matches!(result, Err(ManagerError::Connect(ConnectError::Auth { hop: h, error: AuthError::Cancelled })) if *h == hop)
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_reports_latency_and_fingerprint_without_persistent_changes() {
    let env = trusted_env().await;
    let before = env.vault().list_connections().unwrap();

    let (saved, draft) = env.saved();
    let report = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await.unwrap();
    assert_eq!(report.fingerprint, super::fingerprint(&server_key()));
    assert!(report.latency > Duration::ZERO, "{report:?}");
    assert_eq!(env.server.methods_tried(), ["none", "password"]);
    assert_eq!(env.prompts.passwords.load(Ordering::SeqCst), 0);
    {
        let state = env.manager.state.lock().unwrap();
        assert!(state.pool.is_empty() && state.probes.is_empty() && state.dials.is_empty());
    }
    assert_eq!(env.vault().list_connections().unwrap(), before);
    assert_eq!(env.server.accepted_connections(), 1);
    until(|| env.server.open_connections() == 0, "the trial kept its connection").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_uses_the_given_password() {
    let env = env(Prompts::default()).await;
    env.trust();
    env.store_password(Some("wrong"));
    let before = env.vault().get_connection(env.id).unwrap().unwrap();
    let (saved, draft) = env.saved();
    env.trial(saved, draft, set("secret"), SecretChange::Keep).await.unwrap();
    assert_eq!(env.server.methods_tried(), ["none", "password"]);
    assert_eq!(env.vault().get_connection(env.id).unwrap().unwrap(), before);
    assert_eq!(env.vault().connection_password(env.id).unwrap().unwrap().as_str(), "wrong");
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_keep_is_not_sent_to_a_changed_login() {
    let env = trusted_env().await;
    let other = TestServer::start(ServerConfig::default()).await;
    env.trust_server(&other);
    let localhost = Endpoint {
        host: "localhost".to_owned(),
        port: env.server.port(),
    };
    assert!(env.vault().trust_host_key_if_unknown(&localhost, &server_key()).unwrap());
    let (saved, draft) = env.saved();
    let changed = [
        (
            &other,
            ConnectionDraft {
                port: other.port(),
                ..draft.clone()
            },
        ),
        (
            &env.server,
            ConnectionDraft {
                host: "localhost".to_owned(),
                ..draft.clone()
            },
        ),
        (&env.server, ConnectionDraft { user: "v".to_owned(), ..draft }),
    ];
    for (server, draft) in changed {
        let seen = server.attempts().len();
        let result = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await;
        assert!(cancelled_auth(&result, 0), "{result:?}");
        assert_eq!(server.methods_tried()[seen..], ["none"]);
    }
    assert_eq!(env.prompts.prompted("password"), [PROMPT; 3]);
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_keep_proxy_password_is_not_sent_to_a_changed_proxy() {
    let env = trusted_env().await;
    let proxy = HttpProxy::start(HttpReply::Established).await;
    let config = ProxyConfig {
        kind: ProxyKind::Http,
        host: "127.0.0.1".to_owned(),
        port: proxy.port(),
        user: Some("pu".to_owned()),
    };
    env.edit(|draft| draft.proxy = Some(config.clone()));
    env.vault().set_proxy_password(env.id, Some("proxy-pw")).unwrap();
    let (saved, draft) = env.saved();
    let moved = ConnectionDraft {
        proxy: Some(ProxyConfig {
            host: "localhost".to_owned(),
            ..config
        }),
        ..draft.clone()
    };
    env.trial(saved, draft.clone(), SecretChange::Keep, SecretChange::Keep).await.unwrap();
    let result = env.trial(saved, moved.clone(), SecretChange::Keep, SecretChange::Keep).await;
    assert!(cancelled_auth(&result, 0), "{result:?}");
    env.trial(saved, moved, SecretChange::Keep, set("given")).await.unwrap();
    let result = env.trial(saved, draft, SecretChange::Keep, SecretChange::Clear).await;
    assert!(cancelled_auth(&result, 0), "{result:?}");
    let sent: Vec<_> = proxy.requests().iter().map(|r| r.header("Proxy-Authorization").map(str::to_owned)).collect();
    let basic = |encoded: &str| Some(format!("Basic {encoded}"));
    assert_eq!(sent, [basic("cHU6cHJveHktcHc="), basic("cHU6Z2l2ZW4=")]);
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_stops_when_the_saved_connection_changes() {
    let env = env(Prompts::default()).await;
    env.store_password(Some("old-pw"));
    for password in [SecretChange::Keep, set("secret")] {
        let (vault, id) = (env.vault.clone(), env.id);
        *env.prompts.on_confirm.lock().unwrap() = Some(Box::new(move || {
            vault.lock().unwrap().set_connection_password(id, Some("secret")).unwrap();
        }));
        let (saved, draft) = env.saved();
        let result = env.trial(saved, draft, password, SecretChange::Keep).await;
        assert!(matches!(result, Err(ManagerError::Profile(ConnectionError::RouteChanged))), "{result:?}");
    }
    assert_eq!((env.server.accepted_connections(), env.prompts.confirms.load(Ordering::SeqCst)), (2, 2));
    assert!(env.server.attempts().is_empty(), "{:?}", env.server.attempts());
    assert!(env.trusted().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_banners_are_not_shown() {
    let env = env(Prompts::default()).await;
    let banner = || ServerConfig {
        banner: Some("welcome".to_owned()),
        ..ServerConfig::default()
    };
    let (jump_server, target) = (TestServer::start(banner()).await, TestServer::start(banner()).await);
    env.trust_server(&jump_server);
    env.trust_server(&target);
    let jump = env.jump_to(&jump_server);
    let mut draft = env.saved().1;
    (draft.port, draft.jump) = (target.port(), vec![jump]);
    env.trial(None, draft, set("secret"), SecretChange::Keep).await.unwrap();
    assert_eq!(
        (jump_server.methods_tried(), target.methods_tried()),
        (vec!["none", "password"], vec!["none", "password"])
    );
    assert!(env.prompts.prompted("banner").is_empty());
    let control = open(&env.manager, jump, Mode::NonInteractive).await.unwrap();
    assert_eq!(env.prompts.prompted("banner"), [jump]);
    control.0.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn login_failure_captures_only_the_failing_jump_banner() {
    let env = env(Prompts::default()).await;
    let server = TestServer::start(ServerConfig {
        banner: Some("gateway".into()),
        ..ServerConfig::default()
    })
    .await;
    env.trust_server(&server);
    let jump = env.jump_to(&server);
    env.vault().set_connection_password(jump, Some("wrong")).unwrap();
    env.edit(|draft| draft.jump = vec![jump]);
    let error = env.open(Mode::NonInteractive).await.err().unwrap();
    assert!(!format!("{error:?}").contains("gateway"));
    let ManagerError::Login(login) = error else { panic!("{error:?}") };
    assert_eq!(login.connection, jump);
    assert_eq!(login.banner.as_deref(), Some("gateway"));
    assert_eq!((env.prompts.prompted("banner"), env.prompts.prompted("banner-hop")), (vec![env.id], vec![jump]));
    assert!(login.address.ends_with(&format!(":{}", server.port())));
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_without_a_password_prompts() {
    let env = prompting_env().await;
    let (_, draft) = env.saved();
    env.trial(None, draft, SecretChange::Keep, SecretChange::Keep).await.unwrap();
    assert_eq!(env.prompts.prompted("password"), [PROMPT]);
    let vault = env.vault();
    assert_eq!(vault.list_connections().unwrap().len(), 1);
    for id in [env.id, PROMPT] {
        assert!(vault.connection_password(id).unwrap().is_none());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_confirms_and_trusts_a_new_host_key() {
    let env = env(Prompts::default()).await;
    env.trial(None, env.saved().1, set("secret"), SecretChange::Keep).await.unwrap();
    assert_eq!(env.prompts.prompted("confirm"), [PROMPT]);
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);

    let refusing = super::tests::env(Prompts {
        confirm: false,
        ..Prompts::default()
    })
    .await;
    match refusing.trial(None, refusing.saved().1, set("secret"), SecretChange::Keep).await {
        Err(ManagerError::HostKey {
            connection,
            state: TrustState::Unknown,
            revision: 0,
            ..
        }) => assert_eq!(connection, PROMPT),
        other => panic!("expected an unknown host key, got {other:?}"),
    }
    assert_eq!(refusing.prompts.prompted("confirm"), [PROMPT]);
    assert!(refusing.trusted().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn trial_through_a_saved_jump_host() {
    let env = env(Prompts::default()).await;
    env.trust();
    let jump = env.jump_to(&env.server);
    let mut draft = env.saved().1;
    draft.jump = vec![jump];
    env.trial(None, draft.clone(), set("secret"), SecretChange::Keep).await.unwrap();
    assert_eq!(env.server.forwards(), [("127.0.0.1".to_owned(), u32::from(env.server.port()))]);

    env.vault().replace_host_key(&env.endpoint(), &other_key()).unwrap();
    let revision = env.vault().get_connection(jump).unwrap().unwrap().revision;
    match env.trial(None, draft.clone(), set("secret"), SecretChange::Keep).await {
        Err(ManagerError::HostKey { connection, revision: r, .. }) => assert_eq!((connection, r), (jump, revision)),
        other => panic!("expected HostKey, got {other:?}"),
    }

    let mut incomplete = draft_of(&env.vault().get_connection(jump).unwrap().unwrap());
    incomplete.incomplete = vec![Incomplete::MissingUser];
    env.vault().update_connection(jump, incomplete).unwrap();
    let accepted = env.server.accepted_connections();
    assert_eq!(incomplete_connection(env.trial(None, draft, set("secret"), SecretChange::Keep).await), jump);
    only_the_control(&env.server, accepted).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_stale_and_locked_trials_never_dial() {
    let env = trusted_env().await;
    let (saved, mut draft) = env.saved();
    draft.port = 0;
    let result = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await;
    assert!(
        matches!(result, Err(ManagerError::Profile(ConnectionError::Invalid(ConnectionField::Port)))),
        "{result:?}"
    );

    let (saved, draft) = env.saved();
    env.store_password(Some("secret"));
    let result = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await;
    assert!(matches!(result, Err(ManagerError::Profile(ConnectionError::Changed))), "{result:?}");

    env.manager.set_locked(true);
    let (saved, draft) = env.saved();
    let result = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await;
    assert!(matches!(result, Err(ManagerError::Locked)), "{result:?}");
    assert_eq!(env.prompts.calls(), 0);
    only_the_control(&env.server, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_during_preparation_refuses_the_trial() {
    let env = trusted_env().await;
    let manager = Arc::downgrade(&env.manager);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let manager = manager.upgrade().unwrap();
        manager.set_locked(true);
        manager.set_locked(false);
    }));
    let (saved, draft) = env.saved();
    let result = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await;
    assert!(matches!(result, Err(ManagerError::Locked)), "{result:?}");
    assert!(env.manager.before_commit.lock().unwrap().is_none());
    only_the_control(&env.server, 0).await;
}

struct VaultHeld {
    release: std::sync::mpsc::Sender<()>,
    holder: std::thread::JoinHandle<()>,
}

impl VaultHeld {
    fn by_another_thread(vault: &Arc<Mutex<Vault>>) -> VaultHeld {
        let (held_tx, held) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let vault = vault.clone();
        let holder = std::thread::spawn(move || {
            let _guard = vault.lock().unwrap();
            held_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        held.recv_timeout(WAIT).expect("the vault mutex was never taken");
        VaultHeld { release, holder }
    }

    fn release(self) {
        self.release.send(()).unwrap();
        self.holder.join().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn published_lock_stops_a_parked_trial() {
    let env = env(Prompts::default()).await;
    let (_gate, request_gate) = watch::channel(false);
    let server = TestServer::start(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    env.trust_server(&server);
    let mut draft = env.saved().1;
    draft.port = server.port();
    let trial = env.trial(None, draft, set("secret"), SecretChange::Keep);
    tokio::pin!(trial);
    let exec = || server.requests().iter().any(|names| names.iter().any(|name| name == "exec"));
    tokio::select! {
        result = &mut trial => panic!("the trial ended before its command was answered: {result:?}"),
        () = until(exec, "the system command was never requested") => {}
    }
    let held = VaultHeld::by_another_thread(&env.vault);
    let manager = env.manager.clone();
    let locking = tokio::task::spawn_blocking(move || manager.set_locked(true));
    let result = timeout(trial::SYSTEM_LIMIT / 2, &mut trial)
        .await
        .expect("the trial kept running after the lock");
    assert!(matches!(result, Err(ManagerError::Locked)), "{result:?}");
    until(|| server.open_connections() == 0, "the trial's connection stayed open").await;
    assert!(!locking.is_finished());
    held.release();
    timeout(WAIT, locking).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_change_during_preparation_turns_its_error_into_locked() {
    let env = trusted_env().await;
    let (saved, draft) = env.saved();
    env.store_password(Some("secret"));
    let held = VaultHeld::by_another_thread(&env.vault);
    let trial = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep);
    tokio::pin!(trial);
    tokio::select! {
        biased;
        result = &mut trial => panic!("the trial prepared while the vault was held: {result:?}"),
        () = std::future::ready(()) => {}
    }
    env.manager.locked.send_replace(true);
    env.manager.locked.send_replace(false);
    held.release();
    let result = timeout(WAIT, trial).await.unwrap();
    assert!(matches!(result, Err(ManagerError::Locked)), "{result:?}");
    only_the_control(&env.server, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn locking_aborts_a_running_trial() {
    let env = waiting_for_password().await;
    env.trust();
    let trial = env.trial(None, env.saved().1, SecretChange::Keep, SecretChange::Keep);
    tokio::pin!(trial);
    tokio::select! {
        result = &mut trial => panic!("the trial ended before its password prompt: {result:?}"),
        asked = timeout(WAIT, env.prompts.password_asked.notified()) => asked.unwrap(),
    }
    env.manager.set_locked(true);
    env.manager.set_locked(false);
    let result = timeout(WAIT, trial).await.unwrap();
    assert!(matches!(result, Err(ManagerError::Locked)), "{result:?}");
    until(|| env.prompts.password_drops.load(Ordering::SeqCst) == 1, "the password prompt was kept").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_trial_aborts_the_dial() {
    let env = waiting_for_password().await;
    env.trust();
    let trial = env.spawn_trial();
    timeout(WAIT, env.prompts.password_asked.notified()).await.unwrap();
    assert_eq!(env.server.open_connections(), 1);
    trial.abort();
    assert!(matches!(trial.await, Err(error) if error.is_cancelled()));
    assert!(env.manager.state.lock().unwrap().probes.is_empty());
    until(|| env.prompts.password_drops.load(Ordering::SeqCst) == 1, "the password prompt was kept").await;
    until(|| env.server.open_connections() == 0, "the aborted trial kept its connection").await;
}

#[tokio::test]
async fn ssh_link_reads_port_and_client() {
    let (env, answers) = batch_server().await;
    let _session = env.open(Mode::NonInteractive).await.unwrap();
    answers.push(b"198.51.100.24 51234 10.0.0.2 2222\n".to_vec());
    let link = env.manager.ssh_link(line(&env.manager)).await.unwrap();
    assert_eq!(link.method, rokan_collect::manage::LoginMethod::Password);
    assert_eq!((link.client.as_str(), link.port), ("198.51.100.24", 2222));
    assert_eq!(env.server.accepted_connections(), 1);
    answers.push(b"broken\n".to_vec());
    assert_eq!(env.manager.ssh_link(line(&env.manager)).await, None);
}

#[tokio::test]
async fn reachable_is_true_for_a_live_host() {
    let env = trusted_env().await;
    let _session = env.open(Mode::NonInteractive).await.unwrap();
    let current = line(&env.manager);
    assert!(env.manager.reachable(current, None).await);
    env.manager.lock_vault();
    assert!(!env.manager.reachable(current, None).await);
    assert_eq!(env.server.accepted_connections(), 2);
}

async fn relayed() -> (Env, Relay, Opened) {
    let env = env(Prompts::default()).await;
    let relay = Relay::start(env.server.port()).await;
    env.edit(|draft| draft.port = relay.port());
    let endpoint = Endpoint {
        host: "127.0.0.1".into(),
        port: relay.port(),
    };
    assert!(env.vault().trust_host_key_if_unknown(&endpoint, &server_key()).unwrap());
    env.store_password(Some("secret"));
    let session = env.open(Mode::NonInteractive).await.unwrap();
    (env, relay, session)
}

#[tokio::test]
async fn reachable_is_false_when_the_port_is_closed() {
    let (env, relay, mut session) = relayed().await;
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    relay.retarget(port);
    assert!(!env.manager.reachable(line(&env.manager), None).await);
    assert_echoes(&mut session).await;
}

#[tokio::test]
async fn reachable_is_false_when_the_host_key_changed() {
    let (env, relay, mut session) = relayed().await;
    let moved = TestServer::start(ServerConfig {
        host_key: ed25519_key(0xB1),
        ..Default::default()
    })
    .await;
    relay.retarget(moved.port());
    assert!(!env.manager.reachable(line(&env.manager), None).await);
    assert_eq!(env.prompts.calls(), 0);
    assert_echoes(&mut session).await;
}

#[tokio::test]
async fn reachable_does_not_join_the_pool() {
    let env = trusted_env().await;
    let mut session = env.open(Mode::NonInteractive).await.unwrap();
    let original = pooled(&env.manager);
    assert!(env.manager.reachable(Line(original.id), None).await);
    assert!(Arc::ptr_eq(&original, &pooled(&env.manager)));
    assert_eq!(line(&env.manager), Line(original.id));
    assert!(env.manager.state.lock().unwrap().probes.is_empty());
    assert_echoes(&mut session).await;
    env.edit(|draft| draft.user = "changed".into());
    assert!(!env.manager.reachable(Line(original.id), None).await);
    assert_eq!(env.server.accepted_connections(), 2);
}

#[tokio::test]
async fn reachable_never_prompts() {
    let (env, relay, _session) = relayed().await;
    let changed = TestServer::start(ServerConfig {
        password: "different".into(),
        ..Default::default()
    })
    .await;
    relay.retarget(changed.port());
    assert!(env.manager.reachable(line(&env.manager), None).await);
    assert_eq!(changed.accepted_connections(), 1);
    assert_eq!(env.prompts.calls(), 0);
}

#[tokio::test]
async fn reachable_rejects_jump_authentication_failure() {
    let env = trusted_env().await;
    let jump = TestServer::start(ServerConfig::default()).await;
    let relay = Relay::start(jump.port()).await;
    let id = env.jump_to(&jump);
    let mut draft = draft_of(&env.vault().get_connection(id).unwrap().unwrap());
    draft.port = relay.port();
    env.vault().update_connection(id, draft).unwrap();
    env.vault().set_connection_password(id, Some("secret")).unwrap();
    let endpoint = Endpoint {
        host: "127.0.0.1".into(),
        port: relay.port(),
    };
    env.vault().trust_host_key_if_unknown(&endpoint, &server_key()).unwrap();
    env.edit(|draft| draft.jump = vec![id]);
    let _session = env.open(Mode::NonInteractive).await.unwrap();
    let current = line(&env.manager);
    assert!(env.manager.reachable(current, None).await);
    let denied = TestServer::start(ServerConfig {
        password: "different".into(),
        ..Default::default()
    })
    .await;
    relay.retarget(denied.port());
    assert!(!env.manager.reachable(current, None).await);
    assert_eq!(env.server.accepted_connections(), 2);
    assert_eq!(env.prompts.calls(), 0);
}

#[tokio::test]
async fn reachable_times_out_without_keeping_a_probe() {
    let (env, relay, _session) = relayed().await;
    relay.blackhole();
    let current = line(&env.manager);
    let manager = env.manager.clone();
    let probe = tokio::spawn(async move { manager.reachable(current, None).await });
    until(|| relay.connections() == 2, "no fresh probe").await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(10)).await;
    assert!(!timeout(Duration::from_secs(1), probe).await.unwrap().unwrap());
    assert!(env.manager.state.lock().unwrap().probes.is_empty());
    assert_eq!(line(&env.manager), current);
    assert_eq!(env.prompts.calls(), 0);
}

#[tokio::test]
async fn ssh_records_the_successful_target_method() {
    use rokan_collect::manage::LoginMethod;
    let interactive = env(Prompts::answering("secret")).await;
    interactive.trust();
    interactive.edit(|d| d.auth = vec![AuthRef::KeyboardInteractive]);
    let _session = interactive.open(Mode::Interactive).await.unwrap();
    assert_eq!(pooled(&interactive.manager).method, Some(LoginMethod::KeyboardInteractive));
    let (public, key) = recheck_env(ServerConfig::default()).await;
    public.edit(|d| d.auth = vec![AuthRef::Key(key.id)]);
    let _session = public.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(pooled(&public.manager).method, Some(LoginMethod::Publickey));
}
#[tokio::test]
async fn ssh_port_probe_requires_pinned_key_and_login_and_preserves_password() {
    let env = trusted_env().await;
    let _session = env.open(Mode::NonInteractive).await.unwrap();
    let line = line(&env.manager);
    let denied = TestServer::start(ServerConfig {
        password: "different".into(),
        ..Default::default()
    })
    .await;
    assert!(!env.manager.reachable(line, Some(denied.port())).await);
    let wrong = TestServer::start(ServerConfig {
        host_key: ed25519_key(0xB1),
        ..Default::default()
    })
    .await;
    assert!(!env.manager.reachable(line, Some(wrong.port())).await);
    let relay = Relay::start(env.server.port()).await;
    assert!(env.manager.reachable(line, Some(relay.port())).await);
    assert!(env.manager.save_ssh_port(line, relay.port()).await);
    assert_eq!(env.vault().get_connection(env.id).unwrap().unwrap().port, relay.port());
    let _new = env.open(Mode::NonInteractive).await.unwrap();
}

#[cfg(unix)]
#[test]
fn foreign_paths_in_saved_profiles() {
    let (_data, vault) = crate::testing::vault();
    let home = tempfile::tempdir().unwrap();
    for (socket, file, foreign) in [
        ("run/agent.sock", "team/known_hosts", false),
        ("~/agent.sock", "~/team/known_hosts", false),
        (r"\\.\pipe\openssh-ssh-agent", r"C:\team\known_hosts", true),
    ] {
        let mut draft = crate::testing::draft("team", "example.com");
        draft.options.forward_agent = true;
        draft.auth = vec![AuthRef::AgentPath(socket.into())];
        draft.known_hosts = Some(vec![file.into()]);
        let id = vault.create_connection(draft).unwrap().id;
        let route = resolve(&vault, id).unwrap();
        let hop = &route.hops[0];
        let expected = if foreign { AgentSource::Env } else { AgentSource::Path(socket.into()) };
        assert_eq!(route.agent, Some(expected.clone()));
        assert_eq!(hop.auth, [AuthKind::Agent(expected)]);
        let files = openssh_files(home.path(), hop.known_hosts.as_deref());
        if foreign {
            assert_eq!(files.len(), 2);
            assert!(files.iter().all(|f| matches!(f, OpenSshFile::Missing { explicit: false, .. })));
        } else {
            assert!(matches!(files.as_slice(), [OpenSshFile::Missing { path, explicit: true }] if path == Path::new(file)));
        }
    }
}
