//! Per-hop SSH authentication. Rescan untried candidates after each answer since partial
//! success can unlock earlier methods. Report accepted keys even on partial success. Skip
//! excluded keys and agent certificates. Resolve the environment socket at use time.
//!
//! Stored keys, agent identities and probes share the signer invoked after PK_OK. Authorize
//! both before signing and before releasing the signature. Drop a stored private key before the
//! second check. That check is the last hook before russh queues the packet, so subsequent
//! edits or locking cannot revoke it. The authentication timeout includes the signer.
//!
//! Bound keyboard-interactive rounds by prompt count. Empty rounds require no interaction.
//!
//! shortcut: keyboard-interactive answers are copied into the `Vec<String>` russh takes and are
//! not zeroized there; upgrade when russh accepts zeroizing buffers.
//!
//! Windows uses named pipes only, including modern Pageant (no WM_COPYDATA).
//! Reject embedded NULs before Tokio passes the name to CreateFileW.
//! Follow PuTTY's agent_named_pipe_name.c, cryptoapi.c and get_username.c. PuTTY uses
//! ANSI names. Our wide names agree when the system ANSI code page can represent the user.
//! PuTTY also uses the block as returned if CryptProtectMemory fails.
//! The desktop smoke runs outside Tokio, so its synchronous probe owns a current-thread runtime.

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use russh::client::{AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::signature::Signer as _;
use russh::keys::ssh_encoding::Encode;
use russh::keys::ssh_key::private::KeypairData;
use russh::keys::{HashAlg, PrivateKey, PublicKey};
use russh::{MethodKind, MethodSet, Signer};
use tokio::time::{error::Elapsed, timeout};
use uuid::Uuid;

use crate::transport::{ConnectError, Session};
use crate::{Endpoint, Interaction};

const KBD_PROMPT_LIMIT: usize = 32;

const AGENT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthKind {
    Password,
    PublicKey(Uuid),
    Agent(AgentSource),
    KeyboardInteractive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentSource {
    Env,
    Path(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KbdRequest {
    pub name: String,
    pub instructions: String,
    pub prompts: Vec<KbdPrompt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KbdPrompt {
    pub text: String,
    pub echo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    Cancelled,
    InteractionRequired,
    Locked,
    Exhausted { attempted: Vec<String>, remaining: Vec<String> },
    Agent(String),
    Credential(String),
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyProbe {
    Accepted,
    AcceptedPartial,
    Rejected,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthError::Cancelled => f.write_str("authentication cancelled"),
            AuthError::InteractionRequired => f.write_str("authentication needs user input"),
            AuthError::Locked => f.write_str("Rokan is locked"),
            AuthError::Exhausted { remaining, .. } if remaining.is_empty() => f.write_str("no authentication method left"),
            AuthError::Exhausted { remaining, .. } => write!(f, "no authentication method left (server allows: {})", remaining.join(", ")),
            AuthError::Agent(error) => write!(f, "ssh agent: {error}"),
            AuthError::Credential(error) => write!(f, "credential unavailable: {error}"),
            AuthError::Disconnected => f.write_str("disconnected during authentication"),
        }
    }
}

impl std::error::Error for AuthError {}

type Agent = AgentClient<Box<dyn AgentStream + Send + Unpin>>;

enum Step {
    Done,
    Failed(MethodSet),
    Skip,
}

#[derive(Default)]
struct AgentSlot {
    opened: bool,
    client: Option<Agent>,
    keys: VecDeque<PublicKey>,
}

pub(crate) struct Authenticator<'a> {
    pub(crate) session: &'a mut Session,
    pub(crate) hop: usize,
    pub(crate) endpoint: &'a Endpoint,
    pub(crate) user: &'a str,
    pub(crate) interaction: &'a dyn Interaction,
    pub(crate) timeout: Duration,
}

impl Authenticator<'_> {
    pub(crate) async fn run(&mut self, auth: &[AuthKind]) -> Result<(), ConnectError> {
        let result = timeout(self.timeout, self.session.handle.authenticate_none(self.user)).await;
        let mut offered = match self.outcome(self.reply(result)?)? {
            Step::Failed(offered) => offered,
            _ => return Ok(()),
        };
        let mut attempted = Vec::new();
        let mut tried = vec![false; auth.len()];
        let mut agents = auth.iter().map(|_| AgentSlot::default()).collect::<Vec<_>>();
        loop {
            let next = (0..auth.len()).find(|&i| !tried[i] && offered.contains(&method(&auth[i])));
            let Some(i) = next else {
                let remaining = offered.iter().map(String::from).collect();
                return Err(self.fail(AuthError::Exhausted { attempted, remaining }));
            };
            let name = match &auth[i] {
                AuthKind::Password => "password",
                AuthKind::PublicKey(_) => "publickey",
                AuthKind::KeyboardInteractive => "keyboard-interactive",
                AuthKind::Agent(_) => "agent",
            };
            log::info!(target: "ssh.connect", "authentication hop={} method={name}", self.hop);
            let started = std::time::Instant::now();
            let step = match &auth[i] {
                AuthKind::Password => self.password().await?,
                AuthKind::PublicKey(id) => self.public_key(*id).await?,
                AuthKind::KeyboardInteractive => self.keyboard_interactive().await?,
                AuthKind::Agent(source) => self.agent(&mut agents[i], source).await?,
            };
            log::debug!(target: "ssh.connect", "authentication hop={} method={name} elapsed_ms={}", self.hop, started.elapsed().as_millis());
            tried[i] = !matches!(auth[i], AuthKind::Agent(_)) || agents[i].keys.is_empty();
            match step {
                Step::Done => {
                    self.interaction.authenticated(self.hop, &auth[i]);
                    log::info!(target: "ssh.connect", "authenticated hop={} method={name}", self.hop);
                    return Ok(());
                }
                Step::Failed(now) => {
                    log::debug!(target: "ssh.connect", "authentication incomplete hop={} method={name}", self.hop);
                    let name = String::from(&method(&auth[i]));
                    if !attempted.contains(&name) {
                        attempted.push(name);
                    }
                    offered = now;
                }
                Step::Skip => log::warn!(target: "ssh.connect", "authentication skipped hop={} method={name}", self.hop),
            }
        }
    }

    pub(crate) async fn probe(&mut self, id: Uuid) -> Result<KeyProbe, ConnectError> {
        let key = self.interaction.private_key(self.hop, id).await.map_err(|error| self.fail(error))?;
        let Some(result) = self.sign(key.public_key().clone(), Credential::Key(Some(key))).await? else {
            return Err(self.io("the stored key could not sign"));
        };
        match result {
            AuthResult::Success => Ok(KeyProbe::Accepted),
            AuthResult::Failure { partial_success: true, .. } => Ok(KeyProbe::AcceptedPartial),
            AuthResult::Failure { remaining_methods, .. } if remaining_methods.is_empty() && self.session.is_closed() => {
                Err(self.io("connection closed after signing"))
            }
            AuthResult::Failure { .. } => Ok(KeyProbe::Rejected),
        }
    }

    async fn password(&mut self) -> Result<Step, ConnectError> {
        let password = match self.interaction.password(self.hop, self.endpoint, self.user).await {
            Ok(Some(password)) => password,
            Ok(None) => return Err(self.fail(AuthError::Cancelled)),
            Err(error) => return self.local(error),
        };
        let result = timeout(self.timeout, self.session.handle.authenticate_password(self.user, password.as_str())).await;
        self.outcome(self.reply(result)?)
    }

    async fn public_key(&mut self, id: Uuid) -> Result<Step, ConnectError> {
        let key = match self.interaction.private_key(self.hop, id).await {
            Ok(key) => key,
            Err(error) => return self.local(error),
        };
        if self.interaction.excluded(key.public_key()) {
            return Ok(Step::Skip);
        }
        let public = key.public_key().clone();
        match self.sign(public.clone(), Credential::Key(Some(key))).await? {
            Some(result) => self.accepted(&public, result),
            None => Err(self.fail(AuthError::Disconnected)),
        }
    }

    async fn sign(&mut self, key: PublicKey, credential: Credential<'_>) -> Result<Option<AuthResult>, ConnectError> {
        let hash = self.rsa_hash(&key).await?;
        let mut signer = CheckedSigner {
            interaction: self.interaction,
            hop: self.hop,
            credential,
        };
        let result = timeout(self.timeout, self.session.handle.authenticate_publickey_with(self.user, key, hash, &mut signer)).await;
        match result {
            Err(_) => Err(ConnectError::Timeout { hop: self.hop }),
            Ok(Err(SignError::Send)) => Err(self.lost("session ended while signing".to_owned())),
            Ok(Err(SignError::Refused(error))) => Err(self.fail(error)),
            Ok(Err(SignError::Unsigned | SignError::Key)) => Ok(None),
            Ok(Ok(result)) => Ok(Some(result)),
        }
    }

    async fn keyboard_interactive(&mut self) -> Result<Step, ConnectError> {
        let result = timeout(self.timeout, self.session.handle.authenticate_keyboard_interactive_start(self.user, None)).await;
        let mut response = self.reply(result)?;
        loop {
            let (name, instructions, prompts) = match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(Step::Done),
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    return self.outcome(AuthResult::Failure {
                        remaining_methods,
                        partial_success,
                    });
                }
                KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => (name, instructions, prompts),
            };
            let n = prompts.len();
            if n > KBD_PROMPT_LIMIT {
                let error = format!("{n} keyboard-interactive prompts exceed the limit of {KBD_PROMPT_LIMIT}");
                return Err(ConnectError::Protocol { hop: self.hop, error });
            }
            let mut answers = Vec::new();
            if !prompts.is_empty() {
                if !self.interaction.interactive() {
                    return Err(self.fail(AuthError::InteractionRequired));
                }
                let request = KbdRequest {
                    name,
                    instructions,
                    prompts: prompts.into_iter().map(|p| KbdPrompt { text: p.prompt, echo: p.echo }).collect(),
                };
                let given = match self.interaction.keyboard_interactive(self.hop, &request).await {
                    Ok(Some(given)) => given,
                    Ok(None) => return Err(self.fail(AuthError::Cancelled)),
                    Err(error) => return self.local(error),
                };
                if given.len() != request.prompts.len() {
                    let error = format!("{} answers for {} keyboard-interactive prompts", given.len(), request.prompts.len());
                    return Err(ConnectError::Protocol { hop: self.hop, error });
                }
                answers = given.iter().map(|a| a.as_str().to_owned()).collect();
            }
            let result = timeout(self.timeout, self.session.handle.authenticate_keyboard_interactive_respond(answers)).await;
            response = self.reply(result)?;
        }
    }

    async fn agent(&mut self, slot: &mut AgentSlot, source: &AgentSource) -> Result<Step, ConnectError> {
        if !slot.opened {
            slot.opened = true;
            let Some(mut client) = open_agent(source, self.interaction).await else {
                return Ok(Step::Skip);
            };
            let Ok(Ok(identities)) = timeout(AGENT_TIMEOUT, client.request_identities()).await else {
                return Ok(Step::Skip);
            };
            slot.client = Some(client);
            slot.keys = identities
                .into_iter()
                .filter_map(|identity| match identity {
                    AgentIdentity::PublicKey { key, .. } if !self.interaction.excluded(&key) => Some(key),
                    _ => None,
                })
                .collect();
        }
        let Some(key) = slot.keys.pop_front() else {
            return Ok(Step::Skip);
        };
        let client = match slot.client.take() {
            Some(client) => Some(client),
            None => open_agent(source, self.interaction).await,
        };
        let Some(mut client) = client else {
            return Ok(Step::Skip);
        };
        match self.sign(key.clone(), Credential::Agent(&mut client)).await? {
            Some(result) => {
                slot.client = Some(client);
                self.accepted(&key, result)
            }
            None => Ok(Step::Skip),
        }
    }

    async fn rsa_hash(&self, key: &PublicKey) -> Result<Option<HashAlg>, ConnectError> {
        if !key.algorithm().is_rsa() {
            return Ok(None);
        }
        match self.session.handle.best_supported_rsa_hash().await {
            Ok(Some(hash)) => Ok(hash),
            Ok(None) => Ok(Some(HashAlg::Sha512)),
            Err(error) => Err(self.lost(error.to_string())),
        }
    }

    fn reply<T>(&self, result: Result<Result<T, russh::Error>, Elapsed>) -> Result<T, ConnectError> {
        match result {
            Err(_) => Err(ConnectError::Timeout { hop: self.hop }),
            Ok(Err(error)) => Err(self.lost(error.to_string())),
            Ok(Ok(value)) => Ok(value),
        }
    }

    fn outcome(&self, result: AuthResult) -> Result<Step, ConnectError> {
        match result {
            AuthResult::Success => Ok(Step::Done),
            AuthResult::Failure { remaining_methods, .. } if remaining_methods.is_empty() && self.session.is_closed() => {
                Err(self.fail(AuthError::Disconnected))
            }
            AuthResult::Failure { remaining_methods, .. } => Ok(Step::Failed(remaining_methods)),
        }
    }

    fn accepted(&self, key: &PublicKey, result: AuthResult) -> Result<Step, ConnectError> {
        match result {
            AuthResult::Success => self.interaction.key_accepted(self.hop, key, false),
            AuthResult::Failure { partial_success: true, .. } => self.interaction.key_accepted(self.hop, key, true),
            AuthResult::Failure { .. } => {}
        }
        self.outcome(result)
    }

    fn local(&self, error: AuthError) -> Result<Step, ConnectError> {
        match error {
            AuthError::Credential(_) | AuthError::Agent(_) => Ok(Step::Skip),
            error => Err(self.fail(error)),
        }
    }

    fn lost(&self, error: String) -> ConnectError {
        if self.session.is_closed() {
            return self.fail(AuthError::Disconnected);
        }
        self.io(&error)
    }

    fn io(&self, error: &str) -> ConnectError {
        ConnectError::Io {
            hop: self.hop,
            error: error.to_owned(),
        }
    }

    fn fail(&self, error: AuthError) -> ConnectError {
        ConnectError::Auth { hop: self.hop, error }
    }
}

fn method(kind: &AuthKind) -> MethodKind {
    match kind {
        AuthKind::Password => MethodKind::Password,
        AuthKind::PublicKey(_) | AuthKind::Agent(_) => MethodKind::PublicKey,
        AuthKind::KeyboardInteractive => MethodKind::KeyboardInteractive,
    }
}

impl AgentSource {
    pub(crate) fn env_sock(&self, interaction: &dyn Interaction) -> Option<PathBuf> {
        match self {
            Self::Env => interaction.ssh_auth_sock(),
            Self::Path(_) => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Candidate {
    Socket(PathBuf),
    Pipe(String),
    Pageant,
}

fn agent_candidates(os: &str, source: &AgentSource, env_sock: Option<&Path>) -> Vec<Candidate> {
    let path = match source {
        AgentSource::Env => env_sock,
        AgentSource::Path(path) => Some(path.as_path()),
    };
    if os != "windows" {
        return path.map(|p| Candidate::Socket(p.to_owned())).into_iter().collect();
    }

    const PREFIX: &str = r"\\.\pipe\";
    let mut candidates = Vec::new();
    if let Some(name) = path.and_then(|p| p.as_os_str().to_owned().into_string().ok())
        && name.get(..PREFIX.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
        && !name.contains('\0')
    {
        candidates.push(Candidate::Pipe(name));
    }
    if matches!(source, AgentSource::Env) {
        candidates.push(Candidate::Pipe(r"\\.\pipe\openssh-ssh-agent".into()));
        candidates.push(Candidate::Pageant);
    }
    candidates
}

#[cfg(any(windows, test))]
const PAGEANT_PLAINTEXT: [u8; 16] = *b"Pageant\0\0\0\0\0\0\0\0\0";

#[cfg(any(windows, test))]
fn pageant_pipe_name(user: &str, protected: &[u8]) -> String {
    use ssh_key::sha2::{Digest, Sha256};
    use std::fmt::Write;

    let user = user.split_once('@').map_or(user, |(name, _)| name);
    let mut name = format!(r"\\.\pipe\pageant.{user}.");
    let digest = Sha256::new()
        .chain_update((protected.len() as u32).to_be_bytes())
        .chain_update(protected)
        .finalize();
    for byte in digest {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

#[cfg(windows)]
fn pageant_pipe() -> Option<String> {
    use windows_sys::Win32::Security::Authentication::Identity::{GetUserNameExW, NameUserPrincipal};
    use windows_sys::Win32::Security::Cryptography::{CRYPTPROTECTMEMORY_CROSS_PROCESS, CryptProtectMemory};
    use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;

    let mut len = 0;
    let mut protected = PAGEANT_PLAINTEXT;
    let user = unsafe {
        GetUserNameExW(NameUserPrincipal, std::ptr::null_mut(), &mut len);
        let mut name = vec![0; len as usize];
        if len == 0 || GetUserNameExW(NameUserPrincipal, name.as_mut_ptr(), &mut len) == 0 {
            len = 0;
            GetUserNameW(std::ptr::null_mut(), &mut len);
            name.resize(len as usize, 0);
            if len == 0 || GetUserNameW(name.as_mut_ptr(), &mut len) == 0 {
                return None;
            }
        }
        CryptProtectMemory(protected.as_mut_ptr().cast(), protected.len() as u32, CRYPTPROTECTMEMORY_CROSS_PROCESS);
        String::from_utf16(&name[..name.iter().position(|&c| c == 0)?]).ok()?
    };
    Some(pageant_pipe_name(&user, &protected))
}

pub(crate) async fn connect_agent(source: &AgentSource, env_sock: Option<PathBuf>) -> Option<(Box<dyn AgentStream + Send + Unpin>, String)> {
    let candidates = agent_candidates(std::env::consts::OS, source, env_sock.as_deref());
    #[cfg(unix)]
    if let Some(Candidate::Socket(path)) = candidates.first() {
        let stream = timeout(AGENT_TIMEOUT, tokio::net::UnixStream::connect(path)).await.ok()?.ok()?;
        return Some((Box::new(stream), path.display().to_string()));
    }
    #[cfg(windows)]
    for candidate in candidates {
        let name = match candidate {
            Candidate::Pipe(name) => name,
            Candidate::Pageant => pageant_pipe()?,
            Candidate::Socket(_) => continue,
        };
        if let Ok(Ok(client)) = timeout(AGENT_TIMEOUT, AgentClient::connect_named_pipe(&name)).await {
            return Some((client.into_inner(), name));
        }
    }
    None
}

async fn open_agent(source: &AgentSource, interaction: &dyn Interaction) -> Option<Agent> {
    let (stream, _) = connect_agent(source, source.env_sock(interaction)).await?;
    Some(AgentClient::connect(stream))
}

#[derive(Debug)]
pub enum AgentProbe {
    Absent,
    Listed { via: String, identities: usize },
    Failed(String),
}

pub async fn probe_agent(source: &AgentSource, env_sock: Option<PathBuf>) -> AgentProbe {
    let Some((stream, via)) = connect_agent(source, env_sock).await else {
        return AgentProbe::Absent;
    };
    let mut client = AgentClient::connect(stream);
    match timeout(AGENT_TIMEOUT, client.request_identities()).await {
        Ok(Ok(keys)) => AgentProbe::Listed { via, identities: keys.len() },
        Ok(Err(error)) => AgentProbe::Failed(error.to_string()),
        Err(error) => AgentProbe::Failed(error.to_string()),
    }
}

#[cfg(windows)]
pub fn probe_env_agent() -> AgentProbe {
    match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime.block_on(probe_agent(&AgentSource::Env, std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from))),
        Err(error) => AgentProbe::Failed(error.to_string()),
    }
}

enum SignError {
    Send,
    Unsigned,
    Key,
    Refused(AuthError),
}

impl From<russh::SendError> for SignError {
    fn from(_: russh::SendError) -> Self {
        SignError::Send
    }
}

enum Credential<'a> {
    Key(Option<Arc<PrivateKey>>),
    Agent(&'a mut Agent),
}

struct CheckedSigner<'a> {
    interaction: &'a dyn Interaction,
    hop: usize,
    credential: Credential<'a>,
}

impl Signer for CheckedSigner<'_> {
    type Error = SignError;

    async fn auth_sign(&mut self, key: &AgentIdentity, hash_alg: Option<HashAlg>, to_sign: Vec<u8>) -> Result<Vec<u8>, SignError> {
        self.interaction.authorize_signature(self.hop).await.map_err(SignError::Refused)?;
        let signed = match &mut self.credential {
            Credential::Key(private) => {
                let private = private.take().ok_or(SignError::Key)?;
                append_signature(&private, hash_alg, to_sign).ok_or(SignError::Key)?
            }
            Credential::Agent(agent) => match timeout(AGENT_TIMEOUT, agent.sign_request(key, hash_alg, to_sign)).await {
                Ok(Ok(signed)) => signed,
                Ok(Err(_)) | Err(_) => return Err(SignError::Unsigned),
            },
        };
        self.interaction.authorize_signature(self.hop).await.map_err(SignError::Refused)?;
        Ok(signed)
    }
}

fn append_signature(key: &PrivateKey, hash_alg: Option<HashAlg>, mut to_sign: Vec<u8>) -> Option<Vec<u8>> {
    let signature = match key.key_data() {
        KeypairData::Rsa(keypair) => (keypair, hash_alg).try_sign(&to_sign),
        keypair => keypair.try_sign(&to_sign),
    };
    signature.ok()?.encode_prefixed(&mut to_sign).ok()?;
    Some(to_sign)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_candidates_per_platform() {
        use AgentSource::{Env, Path as Explicit};
        use Candidate::{Pageant, Pipe, Socket};

        let pipe = r"\\.\PIPE\x";
        let default = || Pipe(r"\\.\pipe\openssh-ssh-agent".into());
        for (os, source, env, expected) in [
            ("macos", Env, None, vec![]),
            ("linux", Env, Some("/tmp/s"), vec![Socket("/tmp/s".into())]),
            ("macos", Explicit("/tmp/s".into()), Some("/tmp/other"), vec![Socket("/tmp/s".into())]),
            ("windows", Explicit(pipe.into()), None, vec![Pipe(pipe.into())]),
            ("windows", Explicit(r"\\.\pipe\张 三".into()), Some(pipe), vec![Pipe(r"\\.\pipe\张 三".into())]),
            ("windows", Explicit(format!("{pipe}\0other").into()), None, vec![]),
            ("windows", Explicit("/tmp/s".into()), Some(pipe), vec![]),
            ("windows", Env, Some(pipe), vec![Pipe(pipe.into()), default(), Pageant]),
            ("windows", Env, None, vec![default(), Pageant]),
            ("windows", Env, Some("/tmp/s"), vec![default(), Pageant]),
            ("windows", Env, Some(r"\\host\pipe\x"), vec![default(), Pageant]),
        ] {
            assert_eq!(agent_candidates(os, &source, env.map(Path::new)), expected, "{os} {source:?} {env:?}");
        }
    }

    #[test]
    fn pageant_pipe_name_matches_putty_format() {
        let suffix = "2e9e7389b30cd8240bf15518e9a228d6537dc38d64b2070a189ca2fe5452d492";
        for (user, name) in [("me@CORP.EXAMPLE", "me"), ("张 三", "张 三")] {
            assert_eq!(pageant_pipe_name(user, &PAGEANT_PLAINTEXT), format!(r"\\.\pipe\pageant.{name}.{suffix}"));
        }
    }
}
