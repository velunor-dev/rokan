//! Loopback russh server for authentication, forwarding and channel tests. RawKexServer sends
//! nothing after KEXINIT so tests can distinguish negotiation failure from a stalled exchange.
//!
//! As in OpenSSH AuthenticationMethods, successful steps must form a prefix of a method chain.
//! A public key offer counts as an attempt. Only verified signatures count as signed logins.
//!
//! With exec_home or SFTP enabled, require the per-server exec_password for exec and SFTP even
//! after a successful login by another method. Local commands run as the test user and SFTP
//! paths can follow symlinks outside the root. Use temporary directories. On Unix the fixed
//! /opt/rokan-agent/agent.sock maps to agent.sock under streamlocal_root and is refused without
//! a root. An exec equal to connect_command joins that same socket, as rokan-agent connect does on Windows, and exits
//! with 1 when it cannot. The root check is lexical only. TCP targets and listeners use loopback regardless of
//! the requested name. See sftp.rs for filesystem and fault injection rules.
//!
//! A gate awaited inside a handler stalls the entire session. ExecAnswers consumes replies in
//! request order but waits for stdin EOF and release in separate tasks. For rokan_collect's COMMAND, known by its
//! variable, it exits with 1 and drops the reply unless the word of the first line follows the script. The recorded
//! input is the script alone. Forward listeners
//! belong to the requesting session and are keyed by address and answered port. The forward and
//! cancel gates both wait with the listener open.
//!
//! An open issued inside a handler precedes its reply on the wire. One sent through the session
//! handle follows it. For an early agent open, russh reports confirmation only. By the next
//! shell or exec request the client has answered, so a missing channel means refusal. For
//! session limits a missing packet size can also mean acceptance is pending. Only reclaim a
//! server-closed slot this way after observing acceptance. A held command keeps its slot after the
//! client closed the channel until the test ends it, as OpenSSH does while the process runs.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::ssh_key::certificate::{Builder, CertType};
use russh::keys::ssh_key::private::{Ed25519Keypair, KeypairData};
use russh::keys::{Algorithm, Certificate, PrivateKey, PublicKey};
use russh::server::{self, Auth, ChannelOpenHandle, Msg, PublicKeyOffer, Response, VerifiedPublicKey};
use russh::{Channel, ChannelId, ChannelMsg, ChannelOpenFailure, ChannelReadHalf, ChannelWriteHalf, Disconnect, MethodKind, MethodSet, Preferred, Pty, SshId};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, copy_bidirectional};
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};

use crate::sftp::{SftpConfig, SftpControl};

const RSA: &str = include_str!("../fixtures/rsa");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KbdQuestion {
    pub prompt: String,
    pub echo: bool,
    pub answer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub user: String,
    pub method: &'static str,
    pub algorithm: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub host_key: PrivateKey,
    pub second_host_key: Option<PrivateKey>,
    pub host_certificate: Option<Certificate>,
    pub host_key_algorithms: Vec<Algorithm>,
    pub methods: Vec<Vec<MethodKind>>,
    pub password: String,
    pub authorized_keys: Vec<PublicKey>,
    pub authorized_file: bool,
    pub kbd_rounds: Vec<Vec<KbdQuestion>>,
    pub banner: Option<String>,
    pub drop_after_signature: bool,
    pub offer_gate: Option<watch::Receiver<bool>>,
    pub reject_exec: bool,
    pub open_gate: Option<watch::Receiver<bool>>,
    pub close_after_target: bool,
    pub forward_gate: Option<watch::Receiver<bool>>,
    pub cancel_gate: Option<watch::Receiver<bool>>,
    pub reject_forward: bool,
    pub early_open: bool,
    pub forward_port: Option<u32>,
    pub request_gate: Option<watch::Receiver<bool>>,
    pub data_gate: Option<watch::Receiver<bool>>,
    pub window_size: u32,
    pub shell: String,
    pub exec_home: Option<PathBuf>,
    pub cue: Option<(Vec<u8>, Vec<u8>)>,
    pub agent_reply: bool,
    pub agent_gate: Option<watch::Receiver<bool>>,
    pub agent_open: Option<AgentOpen>,
    pub agent_on_close: bool,
    pub sftp: Option<SftpConfig>,
    pub max_sessions: Option<usize>,
    pub exec_answers: Option<ExecAnswers>,
    pub hold_exec: bool,
    pub streamlocal_root: Option<PathBuf>,
    pub server_id: Option<String>,
    pub connect_command: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ExecAnswers(Arc<Mutex<Answers>>);

#[derive(Debug, Default)]
struct Answers {
    queue: VecDeque<(Vec<u8>, Option<Held>)>,
    requests: Vec<Request>,
}

type Request = Arc<Mutex<(Vec<u8>, Vec<u8>)>>;
type Held = oneshot::Receiver<(Vec<u8>, u32)>;

impl ExecAnswers {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&self, stdout: impl Into<Vec<u8>>) {
        self.0.lock().unwrap().queue.push_back((stdout.into(), None));
    }

    pub fn hold(&self, stdout: impl Into<Vec<u8>>) -> impl FnOnce() {
        let (release, held) = oneshot::channel();
        self.0.lock().unwrap().queue.push_back((stdout.into(), Some(held)));
        move || drop(release)
    }

    pub fn later(&self) -> impl FnOnce(Vec<u8>, u32) + use<> {
        let (answer, held) = oneshot::channel();
        self.0.lock().unwrap().queue.push_back((Vec::new(), Some(held)));
        move |stdout, status| drop(answer.send((stdout, status)))
    }

    pub fn requests(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let script = |request: &Request| {
            let (command, input) = &*request.lock().unwrap();
            (command.clone(), script_of(input).unwrap_or(input).to_vec())
        };
        self.0.lock().unwrap().requests.iter().map(script).collect()
    }

    fn next(&self, command: &[u8]) -> (Request, Vec<u8>, Option<Held>) {
        let mut answers = self.0.lock().unwrap();
        let request = Request::new(Mutex::new((command.to_vec(), Vec::new())));
        answers.requests.push(request.clone());
        let (stdout, held) = answers.queue.pop_front().unwrap_or_default();
        (request, stdout, held)
    }
}

fn script_of(input: &[u8]) -> Option<&[u8]> {
    let word = input.split(|byte| *byte == b'\n').next().filter(|word| word.starts_with(b"rokan-end"))?;
    let end = [b"\n", word, b"\n"].concat();
    input[word.len() + 1..].strip_suffix(&*end)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOpen {
    BeforeReply,
    AfterReply,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            host_key: ed25519_key(0xA0),
            second_host_key: None,
            host_certificate: None,
            host_key_algorithms: Preferred::DEFAULT.key.to_vec(),
            methods: vec![vec![MethodKind::Password], vec![MethodKind::PublicKey], vec![MethodKind::KeyboardInteractive]],
            password: "secret".to_owned(),
            authorized_keys: Vec::new(),
            authorized_file: false,
            kbd_rounds: vec![vec![question("Password: ", false, "secret")]],
            banner: None,
            drop_after_signature: false,
            offer_gate: None,
            reject_exec: false,
            open_gate: None,
            close_after_target: false,
            forward_gate: None,
            cancel_gate: None,
            reject_forward: false,
            early_open: false,
            forward_port: None,
            request_gate: None,
            data_gate: None,
            window_size: server::Config::default().window_size,
            shell: "echo".to_owned(),
            exec_home: None,
            cue: None,
            agent_reply: true,
            agent_gate: None,
            agent_open: None,
            agent_on_close: false,
            sftp: None,
            max_sessions: None,
            exec_answers: None,
            hold_exec: false,
            streamlocal_root: None,
            server_id: None,
            connect_command: None,
        }
    }
}

pub fn question(prompt: &str, echo: bool, answer: &str) -> KbdQuestion {
    KbdQuestion {
        prompt: prompt.to_owned(),
        echo,
        answer: answer.to_owned(),
    }
}

pub fn ed25519_key(seed: u8) -> PrivateKey {
    PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(&[seed; 32])), "test").unwrap()
}

pub fn rsa_key() -> PrivateKey {
    PrivateKey::from_openssh(RSA).unwrap()
}

pub fn host_certificate(host_key: &PrivateKey) -> Certificate {
    let mut builder = Builder::new([7u8; 16], host_key.public_key().key_data().clone(), 0, u64::MAX).unwrap();
    builder.cert_type(CertType::Host).unwrap().all_principals_valid().unwrap();
    builder.sign(&ed25519_key(0xCA)).unwrap()
}

struct Shared {
    config: ServerConfig,
    attempts: Mutex<Vec<Attempt>>,
    signed_logins: AtomicUsize,
    forwards: Mutex<Vec<(String, u32)>>,
    open: AtomicUsize,
    accepted: AtomicUsize,
    sessions: Mutex<Vec<server::Handle>>,
    window_changes: Mutex<Vec<(u32, u32)>>,
    pty_modes: Mutex<Vec<Vec<(Pty, u32)>>>,
    shells: Mutex<Vec<(server::Handle, ChannelId, Log, Ended)>>,
    client_closes: Mutex<Vec<u64>>,
    session_opens: AtomicUsize,
    inputs: Mutex<Vec<Input>>,
    subsystems: Mutex<Vec<String>>,
    flooded: AtomicU64,
    streamlocals: Mutex<Vec<String>>,
    remote_forwards: Mutex<Vec<(String, u32)>>,
    remote_cancels: Mutex<Vec<(String, u32)>>,
    listeners: Mutex<Vec<AbortHandle>>,
    early_confirmed: AtomicUsize,
    requests: Mutex<Vec<Requests>>,
    commands: Mutex<Vec<Vec<u8>>>,
    answered_agents: Mutex<Vec<Solicited>>,
    run_password: Option<String>,
    sftp: Arc<SftpControl>,
}

type Input = Arc<Mutex<Vec<u8>>>;
type Requests = Arc<Mutex<Vec<String>>>;
type Log = Arc<Mutex<Vec<Arrival>>>;
type Ended = Arc<AtomicBool>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsolicited {
    Session,
    DirectTcpip,
    DirectStreamlocal,
    ForwardedTcpip(u32),
    ForwardedStreamlocal,
    Agent,
    X11,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
    End,
    Exit(u32),
    Eof,
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrival {
    Data(Vec<u8>),
    WindowChange(u32, u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Solicited {
    Accepted,
    Rejected(String),
    Failed(String),
}

pub struct TestServer {
    pub addr: SocketAddr,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl TestServer {
    pub async fn start(config: ServerConfig) -> TestServer {
        let russh_config = Arc::new(server::Config {
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            keys: [Some(&config.host_key), config.second_host_key.as_ref()]
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
            certificates: config.host_certificate.iter().cloned().collect(),
            methods: MethodSet::from(&offered(&config.methods, &[])[..]),
            preferred: Preferred {
                key: Cow::Owned(config.host_key_algorithms.clone()),
                ..Preferred::default()
            },
            window_size: config.window_size,
            server_id: config
                .server_id
                .clone()
                .map_or_else(|| server::Config::default().server_id, |id| SshId::Standard(id.into())),
            ..server::Config::default()
        });
        let run_password = (config.sftp.is_some() || config.exec_home.is_some()).then(|| {
            let mut secret = [0u8; 32];
            getrandom::fill(&mut secret).unwrap();
            secret.iter().map(|byte| format!("{byte:02x}")).collect()
        });
        let shared = Arc::new(Shared {
            run_password,
            sftp: Arc::default(),
            config,
            attempts: Mutex::new(Vec::new()),
            signed_logins: AtomicUsize::new(0),
            forwards: Mutex::new(Vec::new()),
            open: AtomicUsize::new(0),
            accepted: AtomicUsize::new(0),
            sessions: Mutex::new(Vec::new()),
            window_changes: Mutex::new(Vec::new()),
            pty_modes: Mutex::new(Vec::new()),
            shells: Mutex::new(Vec::new()),
            client_closes: Mutex::new(Vec::new()),
            session_opens: AtomicUsize::new(0),
            inputs: Mutex::new(Vec::new()),
            subsystems: Mutex::new(Vec::new()),
            flooded: AtomicU64::new(0),
            streamlocals: Mutex::new(Vec::new()),
            remote_forwards: Mutex::new(Vec::new()),
            remote_cancels: Mutex::new(Vec::new()),
            listeners: Mutex::new(Vec::new()),
            early_confirmed: AtomicUsize::new(0),
            requests: Mutex::new(Vec::new()),
            commands: Mutex::new(Vec::new()),
            answered_agents: Mutex::new(Vec::new()),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accept = shared.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let handler = Conn {
                    shared: accept.clone(),
                    done: Vec::new(),
                    round: 0,
                    channels: HashMap::new(),
                    sent: HashMap::new(),
                    may_run: false,
                    listeners: HashMap::new(),
                    early: HashSet::new(),
                    early_agents: HashSet::new(),
                    answering: HashMap::new(),
                    logs: HashMap::new(),
                    cued: HashSet::new(),
                    requests: HashMap::new(),
                    sessions: HashMap::new(),
                    held: HashMap::new(),
                    left: Vec::new(),
                };
                let config = russh_config.clone();
                let shared = accept.clone();
                shared.open.fetch_add(1, Ordering::SeqCst);
                shared.accepted.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(config, stream, handler).await {
                        let _ = session.await;
                    }
                    shared.open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        TestServer { addr, shared, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn exec_password(&self) -> Option<&str> {
        self.shared.run_password.as_deref()
    }

    pub fn sftp(&self) -> &SftpControl {
        &self.shared.sftp
    }

    pub fn attempts(&self) -> Vec<Attempt> {
        self.shared.attempts.lock().unwrap().clone()
    }

    pub fn methods_tried(&self) -> Vec<&'static str> {
        self.attempts().iter().map(|a| a.method).collect()
    }

    pub fn signed_logins(&self) -> usize {
        self.shared.signed_logins.load(Ordering::SeqCst)
    }

    pub async fn disconnect_all(&self, message: &str) {
        let sessions = self.shared.sessions.lock().unwrap().clone();
        for session in sessions {
            let _ = session.disconnect(Disconnect::ByApplication, message.to_owned(), String::new()).await;
        }
    }

    pub fn open_connections(&self) -> usize {
        self.shared.open.load(Ordering::SeqCst)
    }

    pub fn accepted_connections(&self) -> usize {
        self.shared.accepted.load(Ordering::SeqCst)
    }

    pub fn session_opens(&self) -> usize {
        self.shared.session_opens.load(Ordering::SeqCst)
    }

    pub fn forwards(&self) -> Vec<(String, u32)> {
        self.shared.forwards.lock().unwrap().clone()
    }

    pub fn window_changes(&self) -> Vec<(u32, u32)> {
        self.shared.window_changes.lock().unwrap().clone()
    }

    pub fn pty_modes(&self) -> Vec<Vec<(Pty, u32)>> {
        self.shared.pty_modes.lock().unwrap().clone()
    }

    pub async fn output(&self, shell: usize, output: Output) {
        let (handle, id, _, ended) = self.shared.shells.lock().unwrap()[shell].clone();
        if matches!(output, Output::Exit(_) | Output::End | Output::Close) {
            ended.store(true, Ordering::SeqCst);
        }
        let sending = async {
            match output {
                Output::Stdout(data) => handle.data(id, data).await.is_ok(),
                Output::Stderr(data) => handle.extended_data(id, 1, data).await.is_ok(),
                Output::End => handle.eof(id).await.is_ok() && handle.close(id).await.is_ok(),
                Output::Exit(status) => handle.exit_status_request(id, status).await.is_ok(),
                Output::Eof => handle.eof(id).await.is_ok(),
                Output::Close => handle.close(id).await.is_ok(),
            }
        };
        let Ok(sent) = tokio::time::timeout(Duration::from_secs(5), sending).await else {
            panic!("output to shell {shell} not taken by its session within 5 s");
        };
        assert!(sent, "shell {shell} has no session");
    }

    pub fn client_closes(&self) -> Vec<u64> {
        self.shared.client_closes.lock().unwrap().clone()
    }

    pub fn inputs(&self) -> Vec<Vec<u8>> {
        self.shared
            .inputs
            .lock()
            .unwrap()
            .iter()
            .map(|input| {
                let input = input.lock().unwrap();
                script_of(&input).unwrap_or(&input).to_vec()
            })
            .collect()
    }

    pub fn arrivals(&self) -> Vec<Vec<Arrival>> {
        self.shared
            .shells
            .lock()
            .unwrap()
            .iter()
            .map(|(_, _, log, _)| log.lock().unwrap().clone())
            .collect()
    }

    pub fn subsystems(&self) -> Vec<String> {
        self.shared.subsystems.lock().unwrap().clone()
    }

    pub fn flooded(&self) -> u64 {
        self.shared.flooded.load(Ordering::SeqCst)
    }

    pub fn streamlocals(&self) -> Vec<String> {
        self.shared.streamlocals.lock().unwrap().clone()
    }

    pub fn remote_forwards(&self) -> Vec<(String, u32)> {
        self.shared.remote_forwards.lock().unwrap().clone()
    }

    pub fn remote_cancels(&self) -> Vec<(String, u32)> {
        self.shared.remote_cancels.lock().unwrap().clone()
    }

    pub fn early_confirmed(&self) -> usize {
        self.shared.early_confirmed.load(Ordering::SeqCst)
    }

    pub fn requests(&self) -> Vec<Vec<String>> {
        self.shared.requests.lock().unwrap().iter().map(|names| names.lock().unwrap().clone()).collect()
    }

    pub fn commands(&self) -> Vec<Vec<u8>> {
        self.shared.commands.lock().unwrap().clone()
    }

    pub fn answered_agents(&self) -> Vec<Solicited> {
        self.shared.answered_agents.lock().unwrap().clone()
    }

    pub fn forward_listeners(&self) -> usize {
        self.shared.listeners.lock().unwrap().iter().filter(|listener| !listener.is_finished()).count()
    }

    pub async fn open_unsolicited(&self, kind: Unsolicited) -> Solicited {
        let Some(handle) = self.shared.sessions.lock().unwrap().last().cloned() else {
            return Solicited::Failed("no authenticated session".to_owned());
        };
        let opening = async {
            match kind {
                Unsolicited::Session => handle.channel_open_session().await,
                Unsolicited::DirectTcpip => handle.channel_open_direct_tcpip("127.0.0.1", 22, "127.0.0.1", 0).await,
                Unsolicited::DirectStreamlocal => handle.channel_open_direct_streamlocal("/tmp/rokan-unsolicited.sock").await,
                Unsolicited::ForwardedTcpip(port) => handle.channel_open_forwarded_tcpip("127.0.0.1", port, "127.0.0.1", 0).await,
                Unsolicited::ForwardedStreamlocal => handle.channel_open_forwarded_streamlocal("/tmp/rokan-unsolicited.sock").await,
                Unsolicited::Agent => handle.channel_open_agent().await,
                Unsolicited::X11 => handle.channel_open_x11("127.0.0.1", 0).await,
            }
        };
        answer(opening).await.map_or_else(|refused| refused, |_| Solicited::Accepted)
    }

    pub async fn open_agent(&self) -> Result<Channel<Msg>, Solicited> {
        let Some(handle) = self.shared.sessions.lock().unwrap().last().cloned() else {
            return Err(Solicited::Failed("no authenticated session".to_owned()));
        };
        answer(handle.channel_open_agent()).await
    }
}

async fn answer(opening: impl Future<Output = Result<Channel<Msg>, russh::Error>>) -> Result<Channel<Msg>, Solicited> {
    match tokio::time::timeout(Duration::from_secs(5), opening).await {
        Ok(Ok(channel)) => Ok(channel),
        Ok(Err(russh::Error::ChannelOpenFailure(reason))) => Err(Solicited::Rejected(format!("{reason:?}"))),
        Ok(Err(error)) => Err(Solicited::Failed(error.to_string())),
        Err(_) => Err(Solicited::Failed("timed out".to_owned())),
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
        for listener in self.shared.listeners.lock().unwrap().iter() {
            listener.abort();
        }
        self.shared.sftp.release();
    }
}

fn offered(chains: &[Vec<MethodKind>], done: &[MethodKind]) -> Vec<MethodKind> {
    let mut next = Vec::new();
    for chain in chains {
        if let Some(method) = chain.strip_prefix(done).and_then(|rest| rest.first())
            && !next.contains(method)
        {
            next.push(*method);
        }
    }
    next
}

fn from_file(path: &Path) -> Vec<PublicKey> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let options_end = |line: &str| {
        let mut quoted = false;
        line.char_indices()
            .find(|&(_, c)| {
                quoted ^= c == '"';
                !quoted && (c == ' ' || c == '\t')
            })
            .map_or(line.len(), |(i, _)| i)
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            PublicKey::from_openssh(line)
                .or_else(|_| PublicKey::from_openssh(line[options_end(line)..].trim_start()))
                .ok()
        })
        .collect()
}

struct Conn {
    shared: Arc<Shared>,
    done: Vec<MethodKind>,
    round: usize,
    channels: HashMap<ChannelId, Channel<Msg>>,
    sent: HashMap<ChannelId, Arc<AtomicU64>>,
    may_run: bool,
    listeners: HashMap<(String, u32), JoinHandle<()>>,
    early: HashSet<ChannelId>,
    early_agents: HashSet<ChannelId>,
    answering: HashMap<ChannelId, watch::Receiver<bool>>,
    logs: HashMap<ChannelId, Log>,
    cued: HashSet<ChannelId>,
    requests: HashMap<ChannelId, Requests>,
    sessions: HashMap<ChannelId, bool>,
    held: HashMap<ChannelId, Ended>,
    left: Vec<Ended>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        for listener in self.listeners.values() {
            listener.abort();
        }
    }
}

impl Conn {
    fn log(&self, user: &str, method: MethodKind, algorithm: Option<String>) {
        self.shared.attempts.lock().unwrap().push(Attempt {
            user: user.to_owned(),
            method: (&method).into(),
            algorithm,
        });
    }

    fn request(&mut self, channel: ChannelId, name: &str) {
        if let Some(accepted) = self.sessions.get_mut(&channel) {
            *accepted = true;
        }
        if let Some(names) = self.requests.get(&channel) {
            names.lock().unwrap().push(name.to_owned());
        }
    }

    fn allowed(&self, method: MethodKind) -> bool {
        offered(&self.shared.config.methods, &self.done).contains(&method)
    }

    fn reject(&self) -> Auth {
        Auth::Reject {
            proceed_with_methods: Some(MethodSet::from(&offered(&self.shared.config.methods, &self.done)[..])),
            partial_success: false,
        }
    }

    fn succeed(&mut self, method: MethodKind) -> Auth {
        self.done.push(method);
        let chains = &self.shared.config.methods;
        if chains.contains(&self.done) {
            return Auth::Accept;
        }
        Auth::Reject {
            proceed_with_methods: Some(MethodSet::from(&offered(chains, &self.done)[..])),
            partial_success: true,
        }
    }

    fn start(&mut self, id: ChannelId, command: &str, home: Option<PathBuf>, session: &mut server::Session) -> Result<(), russh::Error> {
        let Some(channel) = self.channels.remove(&id) else {
            return Ok(());
        };
        for early in std::mem::take(&mut self.early_agents) {
            if session.max_packet_size(&early) == 0 {
                self.shared.answered_agents.lock().unwrap().push(Solicited::Rejected("refused".to_owned()));
            } else {
                self.early_agents.insert(early);
            }
        }
        match self.answering.remove(&id).or_else(|| self.shared.config.request_gate.clone()) {
            None => session.channel_success(id)?,
            Some(gate) => {
                let handle = session.handle();
                tokio::spawn(async move {
                    if opened(gate).await {
                        let _ = handle.channel_success(id).await;
                    }
                });
            }
        }
        let sent = Arc::new(AtomicU64::new(0));
        self.sent.insert(id, sent.clone());
        let input = Input::default();
        self.shared.inputs.lock().unwrap().push(input.clone());
        let log = Log::default();
        let ended = Ended::default();
        self.shared.shells.lock().unwrap().push((session.handle(), id, log.clone(), ended.clone()));
        if self.shared.config.hold_exec && command == "hold" {
            self.held.insert(id, ended);
        }
        self.logs.insert(id, log);
        match home {
            Some(home) => tokio::spawn(shell(channel, command.to_owned(), home)),
            None => tokio::spawn(serve(channel, command.to_owned(), sent, input, self.shared.clone())),
        };
        Ok(())
    }

    async fn unlisten(&mut self, key: &(String, u32)) -> bool {
        let Some(task) = self.listeners.remove(key) else {
            return false;
        };
        task.abort();
        let _ = task.await;
        true
    }

    fn kbd_round(&self) -> Auth {
        let prompts = self.shared.config.kbd_rounds[self.round]
            .iter()
            .map(|q| (Cow::Owned(q.prompt.clone()), q.echo))
            .collect::<Vec<_>>();
        Auth::Partial {
            name: Cow::Borrowed("test"),
            instructions: Cow::Borrowed(""),
            prompts: Cow::Owned(prompts),
        }
    }
}

impl server::Handler for Conn {
    type Error = russh::Error;

    async fn auth_none(&mut self, user: &str) -> Result<Auth, Self::Error> {
        self.log(user, MethodKind::None, None);
        Ok(self.reject())
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.log(user, MethodKind::Password, None);
        let accepted = match &self.shared.run_password {
            Some(run) => password == run,
            None => password == self.shared.config.password,
        };
        if self.allowed(MethodKind::Password) && accepted {
            self.may_run = self.shared.run_password.is_some();
            return Ok(self.succeed(MethodKind::Password));
        }
        Ok(self.reject())
    }

    async fn auth_publickey_offered(&mut self, user: &str, offer: PublicKeyOffer<'_>) -> Result<Auth, Self::Error> {
        self.log(user, MethodKind::PublicKey, Some(offer.algorithm.to_string()));
        let config = &self.shared.config;
        let listed = config
            .authorized_file
            .then(|| config.exec_home.as_ref().map(|home| from_file(&home.join(".ssh/authorized_keys"))));
        let known = config
            .authorized_keys
            .iter()
            .chain(listed.flatten().iter().flatten())
            .any(|k| k.key_data() == offer.public_key.key_data());
        if !self.allowed(MethodKind::PublicKey) || !known {
            return Ok(self.reject());
        }
        if let Some(gate) = self.shared.config.offer_gate.clone()
            && !opened(gate).await
        {
            return Ok(self.reject());
        }
        Ok(Auth::Accept)
    }

    async fn auth_publickey(&mut self, _user: &str, _key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        self.shared.signed_logins.fetch_add(1, Ordering::SeqCst);
        if self.shared.config.drop_after_signature {
            return Err(russh::Error::Disconnect);
        }
        Ok(self.succeed(MethodKind::PublicKey))
    }

    async fn auth_keyboard_interactive<'a>(&'a mut self, user: &str, _submethods: &str, response: Option<Response<'a>>) -> Result<Auth, Self::Error> {
        let Some(response) = response else {
            self.log(user, MethodKind::KeyboardInteractive, None);
            if !self.allowed(MethodKind::KeyboardInteractive) || self.shared.config.kbd_rounds.is_empty() {
                return Ok(self.reject());
            }
            self.round = 0;
            return Ok(self.kbd_round());
        };
        let answers = response.collect::<Vec<_>>();
        let round = &self.shared.config.kbd_rounds[self.round];
        let correct = answers.len() == round.len() && answers.iter().zip(round).all(|(a, q)| a.as_ref() == q.answer.as_bytes());
        if !correct {
            return Ok(self.reject());
        }
        self.round += 1;
        if self.round < self.shared.config.kbd_rounds.len() {
            return Ok(self.kbd_round());
        }
        Ok(self.succeed(MethodKind::KeyboardInteractive))
    }

    async fn auth_succeeded(&mut self, session: &mut server::Session) -> Result<(), Self::Error> {
        self.shared.sessions.lock().unwrap().push(session.handle());
        Ok(())
    }

    async fn authentication_banner(&mut self) -> Result<Option<String>, Self::Error> {
        Ok(self.shared.config.banner.clone())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.shared.forwards.lock().unwrap().push((host_to_connect.to_owned(), port_to_connect));
        let port = u16::try_from(port_to_connect).unwrap_or(0);
        let (gate, close) = (self.shared.config.open_gate.clone(), self.shared.config.close_after_target);
        tokio::spawn(async move {
            if passes(gate).await {
                bridge(channel, reply, TcpStream::connect(("127.0.0.1", port)).await, close).await;
            }
        });
        Ok(())
    }

    #[cfg(unix)]
    async fn channel_open_direct_streamlocal(
        &mut self,
        channel: Channel<Msg>,
        socket_path: &str,
        reply: ChannelOpenHandle,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.shared.streamlocals.lock().unwrap().push(socket_path.to_owned());
        let root = self.shared.config.streamlocal_root.as_ref();
        let fixed = socket_path == "/opt/rokan-agent/agent.sock";
        let path = match (fixed, root) {
            (true, Some(dir)) => dir.join("agent.sock"),
            _ => PathBuf::from(socket_path),
        };
        let inside = |root: &PathBuf| path.starts_with(root) && !path.components().any(|part| part == Component::ParentDir);
        if (fixed && root.is_none()) || !root.is_none_or(inside) {
            tokio::spawn(async move {
                reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await;
                drop(channel);
            });
            return Ok(());
        }
        let close = self.shared.config.close_after_target;
        tokio::spawn(async move { bridge(channel, reply, UnixStream::connect(path).await, close).await });
        Ok(())
    }

    async fn channel_open_session(&mut self, channel: Channel<Msg>, reply: ChannelOpenHandle, session: &mut server::Session) -> Result<(), Self::Error> {
        self.shared.session_opens.fetch_add(1, Ordering::SeqCst);
        self.sessions.retain(|id, accepted| {
            let known = session.max_packet_size(id) > 0;
            *accepted |= known;
            known || !*accepted
        });
        self.left.retain(|ended| !ended.load(Ordering::SeqCst));
        if self.shared.config.max_sessions.is_some_and(|max| self.sessions.len() + self.left.len() >= max) {
            tokio::spawn(async move {
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
                drop(channel);
            });
            return Ok(());
        }
        self.sessions.insert(channel.id(), false);
        let names = Requests::default();
        self.shared.requests.lock().unwrap().push(names.clone());
        self.requests.insert(channel.id(), names);
        self.channels.insert(channel.id(), channel);
        let gate = self.shared.config.open_gate.clone();
        tokio::spawn(async move {
            if passes(gate).await {
                reply.accept().await;
            }
        });
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], session: &mut server::Session) -> Result<(), Self::Error> {
        if let Some(gate) = self.shared.config.data_gate.clone() {
            opened(gate).await;
        }
        if self.early.contains(&channel) {
            session.data(channel, data.to_vec())?;
        }
        if let Some(log) = self.logs.get(&channel) {
            let mut log = log.lock().unwrap();
            log.push(Arrival::Data(data.to_vec()));
            if let Some((prefix, text)) = &self.shared.config.cue
                && received(&log).starts_with(prefix)
                && self.cued.insert(channel)
            {
                session.data(channel, text.clone())?;
            }
        }
        Ok(())
    }

    async fn channel_open_confirmation(
        &mut self,
        id: ChannelId,
        _max_packet_size: u32,
        _window_size: u32,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if self.early.contains(&id) {
            self.shared.early_confirmed.fetch_add(1, Ordering::SeqCst);
        }
        if self.early_agents.remove(&id) {
            self.shared.answered_agents.lock().unwrap().push(Solicited::Accepted);
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        modes: &[(Pty, u32)],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.request(channel, "pty-req");
        self.shared.pty_modes.lock().unwrap().push(modes.to_vec());
        session.channel_success(channel)
    }

    async fn agent_request(&mut self, channel: ChannelId, session: &mut server::Session) -> Result<bool, Self::Error> {
        self.request(channel, "auth-agent-req@openssh.com");
        if let Some(gate) = self.shared.config.agent_gate.clone() {
            opened(gate).await;
        }
        match self.shared.config.agent_open {
            Some(AgentOpen::BeforeReply) => {
                self.early_agents.insert(session.channel_open_agent()?);
            }
            Some(AgentOpen::AfterReply) => {
                let (answered, answer) = watch::channel(false);
                self.answering.insert(channel, answer);
                let opening = open_agent_logged(session.handle(), self.shared.clone());
                tokio::spawn(async move {
                    opening.await;
                    answered.send_replace(true);
                });
            }
            None => {}
        }
        Ok(self.shared.config.agent_reply)
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.request(channel, "window-change");
        self.shared.window_changes.lock().unwrap().push((col_width, row_height));
        if let Some(log) = self.logs.get(&channel) {
            log.lock().unwrap().push(Arrival::WindowChange(col_width, row_height));
        }
        Ok(())
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut server::Session) -> Result<(), Self::Error> {
        self.request(channel, "shell");
        let shell = self.shared.config.shell.clone();
        self.start(channel, &shell, None, session)
    }

    async fn exec_request(&mut self, channel: ChannelId, data: &[u8], session: &mut server::Session) -> Result<(), Self::Error> {
        self.request(channel, "exec");
        self.shared.commands.lock().unwrap().push(data.to_vec());
        if self.shared.config.reject_exec || (self.shared.run_password.is_some() && !self.may_run) {
            return session.channel_failure(channel);
        }
        #[cfg(unix)]
        if self.shared.config.connect_command.as_ref().is_some_and(|command| command.as_bytes() == data) {
            let Some(open) = self.channels.remove(&channel) else {
                return Ok(());
            };
            session.channel_success(channel)?;
            let socket = self.shared.config.streamlocal_root.as_ref().map(|root| root.join("agent.sock"));
            tokio::spawn(joined(open, socket));
            return Ok(());
        }
        if self.shared.config.hold_exec {
            return self.start(channel, "hold", None, session);
        }
        if let Some(answers) = &self.shared.config.exec_answers {
            let Some(open) = self.channels.remove(&channel) else {
                return Ok(());
            };
            session.channel_success(channel)?;
            let (request, stdout, held) = answers.next(data);
            tokio::spawn(answered(open, request, stdout, held));
            return Ok(());
        }
        let home = self.shared.config.exec_home.clone();
        self.start(channel, &String::from_utf8_lossy(data), home, session)
    }

    async fn subsystem_request(&mut self, channel: ChannelId, name: &str, session: &mut server::Session) -> Result<(), Self::Error> {
        self.request(channel, "subsystem");
        self.shared.subsystems.lock().unwrap().push(name.to_owned());
        let open = self.channels.remove(&channel);
        if let Some(config) = self.shared.config.sftp.clone().filter(|_| name == "sftp" && self.may_run)
            && let Some(open) = open
        {
            session.channel_success(channel)?;
            crate::sftp::serve(open, config, self.shared.sftp.clone()).await;
            return Ok(());
        }
        let Some(open) = open.filter(|_| ["echo", "count", "hello", "flood", "noise"].contains(&name)) else {
            return session.channel_failure(channel);
        };
        session.channel_success(channel)?;
        let input = (name == "hello").then(Input::default);
        if let Some(input) = &input {
            self.shared.inputs.lock().unwrap().push(input.clone());
        }
        tokio::spawn(subsystem(open, name.to_owned(), input, self.shared.clone()));
        Ok(())
    }

    async fn tcpip_forward(&mut self, address: &str, port: &mut u32, session: &mut server::Session) -> Result<bool, Self::Error> {
        self.shared.remote_forwards.lock().unwrap().push((address.to_owned(), *port));
        if self.shared.config.early_open {
            self.early.insert(session.channel_open_forwarded_tcpip(address, *port, "127.0.0.1", 0)?);
        }
        let Ok(requested) = u16::try_from(*port) else {
            return Ok(false);
        };
        if self.shared.config.reject_forward {
            return Ok(false);
        }
        let Ok(listener) = TcpListener::bind(("127.0.0.1", requested)).await else {
            return Ok(false);
        };
        let bound = u32::from(listener.local_addr()?.port());
        let answered = self.shared.config.forward_port.filter(|_| requested == 0).unwrap_or(bound);
        let task = tokio::spawn(listen(listener, session.handle(), address.to_owned(), answered));
        self.shared.listeners.lock().unwrap().push(task.abort_handle());
        let key = (address.to_owned(), answered);
        if let Some(old) = self.listeners.insert(key.clone(), task) {
            old.abort();
        }
        if let Some(gate) = self.shared.config.forward_gate.clone()
            && !opened(gate).await
        {
            self.unlisten(&key).await;
            return Ok(false);
        }
        *port = answered;
        Ok(true)
    }

    async fn cancel_tcpip_forward(&mut self, address: &str, port: u32, _session: &mut server::Session) -> Result<bool, Self::Error> {
        self.shared.remote_cancels.lock().unwrap().push((address.to_owned(), port));
        if let Some(gate) = self.shared.config.cancel_gate.clone()
            && !opened(gate).await
        {
            return Ok(false);
        }
        Ok(self.unlisten(&(address.to_owned(), port)).await)
    }

    async fn channel_close(&mut self, channel: ChannelId, session: &mut server::Session) -> Result<(), Self::Error> {
        if self.shared.config.agent_on_close {
            tokio::spawn(open_agent_logged(session.handle(), self.shared.clone()));
        }
        self.channels.remove(&channel);
        self.sessions.remove(&channel);
        self.left.extend(self.held.remove(&channel));
        self.early.remove(&channel);
        let sent = self.sent.remove(&channel).map_or(0, |sent| sent.load(Ordering::SeqCst));
        self.shared.client_closes.lock().unwrap().push(sent);
        Ok(())
    }
}

async fn open_agent_logged(handle: server::Handle, shared: Arc<Shared>) {
    let answered = answer(handle.channel_open_agent())
        .await
        .map_or_else(|refused| refused, |_| Solicited::Accepted);
    shared.answered_agents.lock().unwrap().push(answered);
}

fn received(log: &[Arrival]) -> Vec<u8> {
    log.iter()
        .filter_map(|arrival| match arrival {
            Arrival::Data(data) => Some(&data[..]),
            Arrival::WindowChange(..) => None,
        })
        .collect::<Vec<_>>()
        .concat()
}

async fn passes(gate: Option<watch::Receiver<bool>>) -> bool {
    match gate {
        Some(gate) => opened(gate).await,
        None => true,
    }
}

async fn opened(mut gate: watch::Receiver<bool>) -> bool {
    gate.wait_for(|open| *open).await.is_ok()
}

async fn listen(listener: TcpListener, handle: server::Handle, connected: String, port: u32) {
    while let Ok((mut tcp, peer)) = listener.accept().await {
        let (handle, connected) = (handle.clone(), connected.clone());
        tokio::spawn(async move {
            let opened = handle.channel_open_forwarded_tcpip(connected, port, peer.ip().to_string(), u32::from(peer.port()));
            if let Ok(channel) = opened.await {
                let _ = copy_bidirectional(&mut channel.into_stream(), &mut tcp).await;
            }
        });
    }
}

static ZEROS: [u8; 64 * 1024] = [0; 64 * 1024];

async fn bridge<S: AsyncRead + AsyncWrite + Unpin>(channel: Channel<Msg>, reply: ChannelOpenHandle, upstream: std::io::Result<S>, close_after_target: bool) {
    let Ok(mut upstream) = upstream else {
        return reply.reject(ChannelOpenFailure::ConnectFailed).await;
    };
    reply.accept().await;
    let mut stream = channel.into_stream();
    if !close_after_target {
        let _ = copy_bidirectional(&mut stream, &mut upstream).await;
        return;
    }
    let (mut from_client, mut to_client) = tokio::io::split(stream);
    let discard = async {
        let _ = tokio::io::copy(&mut from_client, &mut tokio::io::sink()).await;
        std::future::pending::<()>().await
    };
    tokio::select! {
        _ = tokio::io::copy(&mut upstream, &mut to_client) => {}
        () = discard => {}
    }
}

#[cfg(unix)]
async fn joined(channel: Channel<Msg>, socket: Option<PathBuf>) {
    let upstream = match socket {
        Some(path) => UnixStream::connect(path).await.ok(),
        None => None,
    };
    let Some(mut upstream) = upstream else {
        let _ = channel.exit_status(1).await;
        let _ = channel.eof().await;
        let _ = channel.close().await;
        return;
    };
    let _ = copy_bidirectional(&mut channel.into_stream(), &mut upstream).await;
}

async fn serve(channel: Channel<Msg>, command: String, sent: Arc<AtomicU64>, input: Input, shared: Arc<Shared>) {
    let (mut read, write) = channel.split();
    let mut words = command.split_whitespace();
    let status = match words.next() {
        Some("greet") => {
            let _ = write.data_bytes(&b"hello\n"[..]).await;
            let _ = write.extended_data_bytes(1, &b"oops\n"[..]).await;
            3
        }
        Some("flood") => {
            let left = words.next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(u64::MAX);
            if !flood(&mut read, &write, 32 * 1024, left, &[&sent, &shared.flooded]).await {
                return;
            }
            0
        }
        Some("exit") => words.next().and_then(|n| n.parse().ok()).unwrap_or(0),
        Some("close") => {
            let _ = write.close().await;
            return;
        }
        Some("hold") => {
            while take(&mut read, &write, false, |data| input.lock().unwrap().extend_from_slice(data))
                .await
                .is_some()
            {}
            return;
        }
        Some("drain") => match take(&mut read, &write, false, |data| input.lock().unwrap().extend_from_slice(data)).await {
            Some(status) => status,
            None => return,
        },
        other => {
            let greeting = match other {
                Some("query") => Some("\x1b[c"),
                Some("echo") => words.next(),
                _ => None,
            };
            if let Some(greeting) = greeting {
                let _ = write.data_bytes(greeting.as_bytes().to_vec()).await;
            }
            match take(&mut read, &write, true, |data| input.lock().unwrap().extend_from_slice(data)).await {
                Some(status) => status,
                None => return,
            }
        }
    };
    let _ = write.exit_status(status).await;
    let _ = write.eof().await;
    let _ = write.close().await;
}

async fn subsystem(channel: Channel<Msg>, name: String, input: Option<Input>, shared: Arc<Shared>) {
    let (mut read, write) = channel.split();
    match name.as_str() {
        "flood" => {
            flood(&mut read, &write, ZEROS.len(), u64::MAX, &[&shared.flooded]).await;
            return;
        }
        "noise" => {
            for _ in 0..256 {
                if write.extended_data_bytes(1, &ZEROS[..32 * 1024]).await.is_err() {
                    return;
                }
            }
            let _ = write.data_bytes(&b"done"[..]).await;
            let _ = write.eof().await;
            let _ = write.close().await;
            return;
        }
        "hello" => {
            let _ = write.data_bytes(&b"hello"[..]).await;
            let _ = write.eof().await;
        }
        _ => {}
    }
    let mut total = 0;
    let record = |data: &[u8]| {
        total += data.len();
        if let Some(input) = &input {
            input.lock().unwrap().extend_from_slice(data);
        }
    };
    if take(&mut read, &write, name == "echo", record).await.is_none() {
        return;
    }
    if name == "count" {
        let _ = write.data_bytes(total.to_string()).await;
    }
    if name != "hello" {
        let _ = write.eof().await;
    }
    let _ = write.close().await;
}

async fn flood(read: &mut ChannelReadHalf, write: &ChannelWriteHalf<Msg>, block: usize, mut left: u64, sent: &[&AtomicU64]) -> bool {
    let closed = async { while !matches!(read.wait().await, None | Some(ChannelMsg::Close)) {} };
    tokio::pin!(closed);
    while left > 0 {
        let n = left.min(block as u64);
        tokio::select! {
            () = &mut closed => return false,
            result = write.data_bytes(&ZEROS[..n as usize]) => if result.is_err() {
                return false;
            },
        }
        for sent in sent {
            sent.fetch_add(n, Ordering::SeqCst);
        }
        left -= n;
    }
    true
}

async fn shell(channel: Channel<Msg>, command: String, home: PathBuf) {
    let (mut read, write) = channel.split();
    let mut fixture_home = std::ffi::OsString::from("HOME=");
    fixture_home.push(home);
    let mut run = tokio::process::Command::new("/usr/bin/env");
    run.arg("-i")
        .arg(fixture_home)
        .args(["PATH=/usr/bin:/bin:/usr/sbin:/sbin", "/bin/sh", "-c", &command])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    run.process_group(0);
    let Ok(mut child) = run.spawn() else {
        let _ = write.close().await;
        return;
    };
    let (queue, mut queued) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    if let Some(mut input) = child.stdin.take() {
        tokio::spawn(async move {
            while let Some(data) = queued.recv().await {
                if input.write_all(&data).await.is_err() {
                    break;
                }
            }
        });
    }
    let (mut stdin, mut stdout) = (Some(queue), child.stdout.take().unwrap());
    let (mut buffer, mut output_done) = (vec![0; 32 * 1024], false);
    let status = loop {
        tokio::select! {
            message = read.wait() => match message {
                Some(ChannelMsg::Data { data }) => {
                    if let Some(input) = &stdin && input.send(data.to_vec()).is_err() {
                        stdin = None;
                    }
                }
                Some(ChannelMsg::Eof) => stdin = None,
                None | Some(ChannelMsg::Close) => return,
                Some(_) => {}
            },
            read = stdout.read(&mut buffer), if !output_done => match read {
                Ok(0) | Err(_) => output_done = true,
                Ok(n) => {
                    if write.data_bytes(buffer[..n].to_vec()).await.is_err() {
                        return;
                    }
                }
            },
            status = child.wait(), if output_done => break status.ok().and_then(|status| status.code()).map_or(255, |code| code as u32),
        }
    };
    let _ = write.exit_status(status).await;
    let _ = write.eof().await;
    let _ = write.close().await;
}

async fn answered(channel: Channel<Msg>, request: Request, stdout: Vec<u8>, held: Option<Held>) {
    let (mut read, write) = channel.split();
    let stdin = |data: &[u8]| request.lock().unwrap().1.extend_from_slice(data);
    let follow = request.lock().unwrap().0.starts_with(b"/bin/sh -c 'IFS= read -r job");
    if follow {
        loop {
            let data = match read.wait().await {
                Some(ChannelMsg::Data { data }) => data,
                None | Some(ChannelMsg::Close | ChannelMsg::Eof) => return,
                _ => continue,
            };
            stdin(&data);
            if data.ends_with(b"\n") {
                break;
            }
        }
    } else if take(&mut read, &write, false, stdin).await.is_none() {
        return;
    }
    let cut_off = {
        let (command, input) = &*request.lock().unwrap();
        command.windows(7).any(|word| word == b"rokan_e") && script_of(input).is_none()
    };
    let closed = async { while !matches!(read.wait().await, None | Some(ChannelMsg::Close)) {} };
    let reply = async {
        let (stdout, status) = match held {
            _ if cut_off => (Vec::new(), 1),
            Some(held) => held.await.unwrap_or((stdout, 0)),
            None => (stdout, 0),
        };
        let _ = write.data_bytes(stdout).await;
        let _ = write.exit_status(status).await;
        let _ = write.eof().await;
        let _ = write.close().await;
    };
    tokio::select! {
        () = closed => {}
        () = reply => {}
    }
}

async fn take(read: &mut ChannelReadHalf, write: &ChannelWriteHalf<Msg>, echo: bool, mut record: impl FnMut(&[u8])) -> Option<u32> {
    loop {
        match read.wait().await {
            Some(ChannelMsg::Data { data }) => {
                record(&data);
                if echo && write.data_bytes(data).await.is_err() {
                    return None;
                }
            }
            Some(ChannelMsg::Eof) => return Some(0),
            None | Some(ChannelMsg::Close) => return None,
            Some(_) => {}
        }
    }
}

pub struct RawKexServer {
    pub addr: SocketAddr,
    task: JoinHandle<()>,
}

impl RawKexServer {
    pub async fn start(host_key_algorithms: &str) -> RawKexServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut greeting = b"SSH-2.0-rokan_raw_kex\r\n".to_vec();
        greeting.extend(kexinit(host_key_algorithms));
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let greeting = greeting.clone();
                tokio::spawn(async move {
                    if stream.write_all(&greeting).await.is_ok() {
                        let mut sink = [0u8; 4096];
                        while matches!(stream.read(&mut sink).await, Ok(n) if n > 0) {}
                    }
                });
            }
        });
        RawKexServer { addr, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }
}

impl Drop for RawKexServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn kexinit(host_key_algorithms: &str) -> Vec<u8> {
    let cipher = "chacha20-poly1305@openssh.com";
    let mac = "hmac-sha2-256";
    let lists = ["curve25519-sha256", host_key_algorithms, cipher, cipher, mac, mac, "none", "none", "", ""];
    let mut payload = vec![20u8];
    payload.extend([0u8; 16]);
    for list in lists {
        payload.extend((list.len() as u32).to_be_bytes());
        payload.extend(list.as_bytes());
    }
    payload.push(0);
    payload.extend(0u32.to_be_bytes());
    let mut padding = 8 - (payload.len() + 5) % 8;
    if padding < 4 {
        padding += 8;
    }
    let mut packet = ((payload.len() + padding + 1) as u32).to_be_bytes().to_vec();
    packet.push(padding as u8);
    packet.extend(payload);
    packet.extend(vec![0u8; padding]);
    packet
}

#[cfg(test)]
mod tests {
    use russh::client;
    use russh::keys::PublicKeyOrCertificate;

    use super::*;

    struct Client;

    async fn soon<T>(what: &str, step: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(10), step)
            .await
            .unwrap_or_else(|_| panic!("{what} got no answer within 10 s"))
    }

    impl client::Handler for Client {
        type Error = russh::Error;

        async fn check_server_key(&mut self, _key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
            Ok(true)
        }
    }

    async fn answering(config: ServerConfig) -> (TestServer, client::Handle<Client>) {
        let server = TestServer::start(config).await;
        let stream = TcpStream::connect(server.addr).await.unwrap();
        let mut client = client::connect_stream(Arc::new(client::Config::default()), stream, Client).await.unwrap();
        assert!(client.authenticate_password("test", "secret").await.unwrap().success());
        (server, client)
    }

    async fn started(client: &client::Handle<Client>, command: &str) -> Channel<client::Msg> {
        let mut channel = client.channel_open_session().await.unwrap();
        channel.exec(true, command).await.unwrap();
        while !matches!(channel.wait().await.unwrap(), ChannelMsg::Success) {}
        channel
    }

    async fn heard(mut channel: Channel<client::Msg>) -> Vec<String> {
        let mut heard = Vec::new();
        while let Some(message) = channel.wait().await {
            heard.push(match message {
                ChannelMsg::Data { data } => format!("data {}", String::from_utf8_lossy(&data)),
                ChannelMsg::ExitStatus { exit_status } => format!("exit {exit_status}"),
                ChannelMsg::Eof => "eof".to_owned(),
                ChannelMsg::Close => "close".to_owned(),
                _ => continue,
            });
        }
        heard
    }

    #[tokio::test]
    async fn a_held_exec_answers_when_released() {
        soon("the test", async {
            let answers = ExecAnswers::new();
            let (_server, client) = answering(ServerConfig {
                exec_answers: Some(answers.clone()),
                ..ServerConfig::default()
            })
            .await;
            let release = answers.hold("held");
            answers.push("free");
            let first = started(&client, "first").await;
            first.eof().await.unwrap();
            let first = tokio::spawn(heard(first));
            let second = started(&client, "second").await;
            second.eof().await.unwrap();
            assert_eq!(heard(second).await, ["data free", "exit 0", "eof", "close"]);
            assert!(!first.is_finished(), "the held exec was answered");
            release();
            assert_eq!(first.await.unwrap(), ["data held", "exit 0", "eof", "close"]);
        })
        .await;
    }

    #[tokio::test]
    async fn an_exit_output_reports_its_status() {
        soon("the test", async {
            let (server, client) = answering(ServerConfig {
                hold_exec: true,
                ..ServerConfig::default()
            })
            .await;
            let orders = [
                (vec![Output::Exit(7), Output::Eof, Output::Close], vec!["exit 7", "eof", "close"]),
                (vec![Output::Eof, Output::Exit(0), Output::Close], vec!["eof", "exit 0", "close"]),
                (vec![Output::Exit(3), Output::Close], vec!["exit 3", "close"]),
                (vec![Output::Close], vec!["close"]),
            ];
            for (shell, (order, expected)) in orders.into_iter().enumerate() {
                let channel = started(&client, "exit 9").await;
                for output in order {
                    server.output(shell, output).await;
                }
                assert_eq!(heard(channel).await, expected);
            }
        })
        .await;
    }

    #[tokio::test]
    async fn authorized_keys_file_is_read_per_offer() {
        soon("the test", async {
            let home = tempfile::tempdir().unwrap();
            let server = TestServer::start(ServerConfig {
                exec_home: Some(home.path().to_owned()),
                authorized_file: true,
                methods: vec![vec![MethodKind::PublicKey]],
                ..ServerConfig::default()
            })
            .await;
            let (key, other) = (ed25519_key(1), ed25519_key(2));
            let login = |key: &PrivateKey| {
                let key = Arc::new(key.clone());
                async move {
                    let stream = TcpStream::connect(server.addr).await.unwrap();
                    let mut client = client::connect_stream(Arc::new(client::Config::default()), stream, Client).await.unwrap();
                    let signer = russh::keys::PrivateKeyWithHashAlg::new(key, None);
                    client.authenticate_publickey("test", signer).await.unwrap().success()
                }
            };
            let file = home.path().join(".ssh/authorized_keys");
            let line = |key: &PrivateKey| key.public_key().to_openssh().unwrap();
            assert!(!login(&key).await);
            std::fs::create_dir(home.path().join(".ssh")).unwrap();
            std::fs::write(&file, format!("# {}\n\n{} c\n", line(&key), line(&other))).unwrap();
            assert!(!login(&key).await);
            assert!(login(&other).await);
            std::fs::write(&file, format!("{}\r\n", line(&key))).unwrap();
            assert!(login(&key).await);
            assert!(!login(&other).await);
            std::fs::write(&file, format!("{:<1$}\n", "#", line(&key).len())).unwrap();
            assert!(!login(&key).await);
            std::fs::write(&file, format!("from=\"a b\",no-pty {} c\n", line(&key))).unwrap();
            assert!(login(&key).await);
        })
        .await;
    }
}
