//! Lifecycle commands wait for input after the second trust check. The fixed root script
//! travels in argv, leaving stdin exclusively for sudo after the one-use token. Never
//! forward remote diagnostics to the caller. Only upgrades can use an older protocol.
//! Only capture bounded diagnostics for fixed commands without passwords or binary input.
//! Channel close emits a single record, even when stderr arrives in many packets.
//! An upload is a new 0600 file `<stem>.<token>` in the user's home. The agent copies it before it replies, so the
//! caller removes it after any reply. When the connection is lost first, or the call is dropped, the file stays there.
//! The install script writes the program to disk before it stops the old agent. When a later step fails on Linux, it
//! starts what is installed again, since systemd does not restart a unit that was stopped.
//! `agent_install` does not read the path from the upload's reply: its root script builds it from the same token.
//!
//! Windows has no socket to forward: the link is an exec of the agent's `connect`. Not installed, not running and not
//! allowed all look the same there, a channel that ends before the first reply, and count as no agent; the probe tells
//! them apart. A refused channel means the server's session limit, never a missing agent. A login shell that is
//! PowerShell runs the user's profile first, so lines before the first reply head are skipped. What a
//! profile prints without a line end hides the reply behind it, and the agent then counts as unavailable or absent.
//! After an update there, stopping and starting the service may take most of a minute.
//!
//! The Windows scripts run in PowerShell as the login user, who has to be an administrator already: there is no sudo.
//! The executable goes to the user's home over SFTP and is only trusted once it is copied into the program folder, which
//! administrators alone can write. The agent's own `install` and `uninstall` do the rest and end with a word. A login
//! shell that is neither cmd nor PowerShell has no agent, because Git Bash rewrites the `/c` of the link's command.
//!
//! For safety, every test that sends the probe, upload, install or uninstall script uses a server built by `answering`,
//! whose exec requests are answered by `ExecAnswers` and whose `exec_home` is unset, so nothing it sends can run on this
//! machine.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use rokan_collect::{BODY_LIMIT, COMMAND, Head, Request, decode_status, sh_input};
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner};
use rokan_ssh::stream::{StreamChannel, StreamTarget};
use sha2::{Digest as _, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::unbounded_channel;

use super::collect::{DEADLINE, on_runtime};
use super::exec::limited;
use super::manage::{ManageFault, transport};
use super::manager::{Entry, Line};
use super::path::shown_path;
use super::sftp::shared;
use super::windows::{LoginShell, login_shell, powershell, ps_input, ps_quote};
use super::{ConnectionManager, ManagerError};
use crate::vault::open::{VaultError, random_uuid};

use rokan_collect::agent::WINDOWS_PROGRAM_SDDL;
use rokan_collect::quote;
use rokan_collect::session::AGENT_TRUST;
use tokio::time::{sleep, timeout};
use zeroize::Zeroizing;

pub(super) const SOCKET: &str = "/opt/rokan-agent/agent.sock";
const HEAD_LIMIT: usize = 32;
const CONNECT: &str = r#"cmd /c "C:\Program Files\Rokan Agent\rokan-agent.exe" connect"#;
const NOISE_LIMIT: usize = 4096;

pub(super) struct Link {
    pub(super) stream: StreamChannel,
}

impl Link {
    pub(super) async fn open(entry: &Entry) -> Result<Link, ManageFault> {
        Self::if_present(entry).await?.ok_or(ManageFault::Unavailable)
    }

    pub(super) async fn if_present(entry: &Entry) -> Result<Option<Link>, ManageFault> {
        Self::connect(entry, false).await
    }

    async fn connect(entry: &Entry, upgrade: bool) -> Result<Option<Link>, ManageFault> {
        let owner = ChannelOwner::Command(random_uuid().map_err(|_| ManageFault::Unavailable)?);
        let windows = entry.transport.windows();
        let target = if windows {
            StreamTarget::Exec(CONNECT.to_owned())
        } else {
            StreamTarget::DirectStreamlocal(SOCKET.to_owned())
        };
        let mut stream = match entry.transport.open_stream(owner, target).await {
            Ok(stream) => stream,
            Err(ChannelError::Refused(_)) if !windows => return Ok(None),
            Err(_) => return Err(ManageFault::Unavailable),
        };
        let answer = if windows {
            match timeout(DEADLINE, Self::first(&mut stream)).await {
                Ok(Ok(Some(answer))) => answer,
                Ok(Ok(None)) => return Ok(None),
                _ => return Err(ManageFault::Unavailable),
            }
        } else {
            Self::exchange(&mut stream, Request::Status).await.map_err(|_| ManageFault::Unavailable)?
        };
        let body = answer.map_err(transport)?;
        let status = std::str::from_utf8(&body).ok().and_then(decode_status).ok_or(ManageFault::Unavailable)?;
        let conn = entry.connection;
        log::debug!(target: "agent", "reply=agent.status protocol={} conn={conn}", status.protocol);
        if status.protocol > rokan_collect::PROTOCOL {
            log::error!(target: "agent", "client outdated protocol={} conn={conn}", status.protocol);
            return Err(ManageFault::AppOutdated);
        }
        if !upgrade && status.protocol < rokan_collect::PROTOCOL {
            log::error!(target: "agent", "agent outdated protocol={} conn={conn}", status.protocol);
            return Err(ManageFault::NeedsUpdate);
        }
        Ok(Some(Link { stream }))
    }

    pub(super) async fn ask(&mut self, request: Request, limit: Duration) -> Result<Result<Vec<u8>, String>, ChannelError> {
        if request.body_len() > BODY_LIMIT || matches!(&request, Request::Signal(body) if body.len() > rokan_collect::agent::SIGNAL_LIMIT) {
            return Ok(Err("invalid".to_owned()));
        }
        tokio::time::timeout(limit, Self::exchange(&mut self.stream, request))
            .await
            .unwrap_or(Err(ChannelError::Closed))
    }

    async fn exchange(stream: &mut StreamChannel, request: Request) -> Result<Result<Vec<u8>, String>, ChannelError> {
        Self::send(stream, request).await?;
        Self::frame(stream).await
    }

    async fn first(stream: &mut StreamChannel) -> Result<Option<Result<Vec<u8>, String>>, ChannelError> {
        let _ = Self::send(stream, Request::Status).await;
        let mut line = Vec::new();
        for _ in 0..NOISE_LIMIT {
            match stream.read_u8().await {
                Ok(b'\n') => match Head::parse(&line) {
                    Some(head) => return Self::body(stream, head).await.map(Some),
                    None => line.clear(),
                },
                Ok(byte) => line.push(byte),
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(error) => return Err(closed(error)),
            }
        }
        Err(ChannelError::Closed)
    }

    pub(super) async fn send(stream: &mut (impl tokio::io::AsyncWrite + Unpin), request: Request) -> Result<(), ChannelError> {
        stream.write_all(request.line().as_bytes()).await.map_err(closed)?;
        stream.write_all(&request.body()).await.map_err(closed)?;
        stream.flush().await.map_err(closed)
    }

    pub(super) async fn frame(stream: &mut (impl tokio::io::AsyncRead + Unpin)) -> Result<Result<Vec<u8>, String>, ChannelError> {
        let mut head = Vec::new();
        while head.last() != Some(&b'\n') {
            if head.len() == HEAD_LIMIT {
                return Err(ChannelError::Closed);
            }
            head.push(stream.read_u8().await.map_err(closed)?);
        }
        let head = Head::parse(&head[..head.len() - 1]).ok_or(ChannelError::Closed)?;
        Self::body(stream, head).await
    }

    async fn body(stream: &mut (impl tokio::io::AsyncRead + Unpin), head: Head) -> Result<Result<Vec<u8>, String>, ChannelError> {
        match head {
            Head::Ok(length) => {
                let mut body = vec![0; length];
                stream.read_exact(&mut body).await.map_err(closed)?;
                Ok(Ok(body))
            }
            Head::Error(word) => Ok(Err(word)),
        }
    }
}

fn closed(_: std::io::Error) -> ChannelError {
    ChannelError::Closed
}

const PROBE: &str = include_str!("agent_probe.sh");
const INSTALL: &str = include_str!("agent_install.sh");
const UNINSTALL: &str = include_str!("agent_uninstall.sh");
const RUN_WINDOWS: &str = include_str!("agent_run.ps1");
const PROBE_WINDOWS: &str = include_str!("agent_probe.ps1");
const INSTALL_WINDOWS: &str = include_str!("agent_install.ps1");
const UNINSTALL_WINDOWS: &str = include_str!("agent_uninstall.ps1");
const UPLOAD: &str = r#"/bin/sh -c 'read -r t && [ "$t" = @TOKEN@ ] || exit 1
case "$HOME" in /*) ;; *) exit 1 ;; esac
umask 077
set -C
f="$HOME/@STEM@.@TOKEN@"
cat > "$f" && printf "rokan-upload @TOKEN@ %s\n" "$f"'"#;
const CLEANUP: &str = r#"case "$HOME" in /*) rm -f "$HOME/@STEM@.@TOKEN@" ;; esac"#;
const SESSIONS: &str = r#"@TRUST@
case "$HOME" in /*) ;; *) exit 1 ;; esac
d="$HOME/.local/share/rokan-agent"
if [ -e "$d/sessions" ] || [ -L "$d/sessions" ]; then
    trusted_agent || exit 127
    /opt/rokan-agent/bin/rokan-agent session end "$d" >/dev/null 2>&1 || {
        ls "$d/sessions/" >/dev/null 2>&1 || exit 1
        for f in "$d"/sessions/*.sock; do
            if [ -e "$f" ] || [ -L "$f" ]; then exit 1; fi
        done
    }
fi
rm -rf "$d" || exit 2"#;
const TOKEN: &str = "@TOKEN@";
const STEM: &str = "@STEM@";
const AGENT_STEM: &str = ".rokan-agent.new";
const PLUGIN_STEM: &str = ".rokan-plugin.new";
const SUM: &str = "@SUM@";
const UPLOAD_WAIT: Duration = Duration::from_secs(60);
const INSTALL_WAIT: Duration = Duration::from_secs(90);
const UNINSTALL_WAIT: Duration = Duration::from_secs(30);

type Token = [u8; 8];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentArch {
    X86_64,
    Aarch64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSystem {
    Linux,
    Mac,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentTarget {
    pub system: AgentSystem,
    pub arch: AgentArch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootAccess {
    Root,
    Sudo,
    Password,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRun {
    Absent,
    Stopped,
    Denied,
    Running { protocol: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProbe {
    pub target: Option<AgentTarget>,
    pub init: bool,
    pub root: RootAccess,
    pub others: u32,
    pub version: Option<String>,
    pub sum: Option<[u8; 32]>,
    pub run: AgentRun,
    pub foreign: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFailure {
    UnsupportedSystem,
    UnsupportedShell,
    NoInit,
    Foreign,
    Upload,
    Checksum,
    Execute,
    Start,
    Password,
    Sudoer,
    Tty,
    Root,
    Stop,
    Remove,
    Older,
    Busy,
    PendingFirewall,
    PendingSites,
    MissingFlock,
    Blocked,
    Unknown,
}

#[derive(Debug)]
pub enum AgentError {
    Failed(AgentFailure),
    Paused,
    Unsupported,
    Manager(ManagerError),
}

impl From<ManagerError> for AgentError {
    fn from(error: ManagerError) -> Self {
        AgentError::Manager(error)
    }
}

/// A file `upload_file` left in the user's home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub path: String,
    pub token: [u8; 8],
}

impl ConnectionManager {
    pub async fn upload_file(self: &Arc<Self>, line: Line, bytes: Arc<[u8]>) -> Result<Upload, AgentError> {
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let token = token()?;
            let stdout = manager.upload(line, &token, PLUGIN_STEM, &bytes).await?;
            match uploaded(&stdout, &token, PLUGIN_STEM) {
                Ok(path) => Ok(Upload { path: path.into(), token }),
                Err(failure) => {
                    manager.cleanup(line, &token, PLUGIN_STEM).await;
                    Err(AgentError::Failed(failure))
                }
            }
        })
        .await
    }

    pub async fn remove_upload(self: &Arc<Self>, line: Line, upload: &Upload) {
        let (manager, token) = (self.clone(), upload.token);
        let _ = on_runtime(&self.runtime, async move {
            manager.cleanup(line, &token, PLUGIN_STEM).await;
            Ok::<_, ManagerError>(())
        })
        .await;
    }

    pub async fn agent_probe(self: &Arc<Self>, line: Line) -> Result<AgentProbe, AgentError> {
        let conn = self.line_connection(line);
        let manager = self.clone();
        let probing = async move {
            let token = token()?;
            if manager.line_windows(line) {
                return manager.probe_windows(line, &token).await;
            }
            let (stdout, _) = manager
                .agent_exec(line, COMMAND, sh_input(&[fill(PROBE, &token).as_bytes()]), true, DEADLINE)
                .await?;
            probed(&stdout, &token).map_err(AgentError::Failed)
        };
        on_runtime(&self.runtime, probing)
            .await
            .inspect(|probe| log::info!(target: "agent", "probe run={:?} target={:?} conn={conn}", probe.run, probe.target))
            .inspect_err(|e| {
                if let AgentError::Failed(reason) = e {
                    log::error!(target: "agent", "probe failed reason={reason:?} conn={conn}");
                }
            })
    }

    pub async fn agent_install(self: &Arc<Self>, line: Line, executable: Vec<u8>, password: Option<Zeroizing<String>>) -> Result<(), AgentError> {
        let conn = self.line_connection(line);
        let installing = conn.clone();
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let token = token()?;
            let sum = hex::encode(Sha256::digest(&executable));
            if manager.line_windows(line) {
                let path = manager.upload_windows(line, &token, &executable).await?;
                log::info!(target: "agent", "installing conn={installing}");
                let script = fill(INSTALL_WINDOWS, &token)
                    .replace(SUM, &sum)
                    .replace("@SDDL@", WINDOWS_PROGRAM_SDDL)
                    .replace("@FILE@", &ps_quote(&shown_path(&path)));
                let result = manager.agent_script(line, script, INSTALL_WAIT).await;
                manager.cleanup_windows(line, &path).await;
                return installed(&result?, &token).map_err(AgentError::Failed);
            }
            let script = fill(INSTALL, &token).replace(SUM, &sum);
            manager.upload(line, &token, AGENT_STEM, &executable).await?;
            log::info!(target: "agent", "installing conn={installing}");
            let result = manager.root(line, &token, &script, password.as_ref().map(|s| s.as_str())).await;
            manager.cleanup(line, &token, AGENT_STEM).await;
            installed(&result?, &token).map_err(AgentError::Failed)
        })
        .await
        .inspect(|_| log::info!(target: "agent", "install complete conn={conn}"))
        .inspect_err(|e| {
            if let AgentError::Failed(reason) = e {
                log::error!(target: "agent", "install failed reason={reason:?} conn={conn}");
            }
        })
    }

    pub async fn agent_uninstall(self: &Arc<Self>, line: Line, password: Option<Zeroizing<String>>) -> Result<(), AgentError> {
        let conn = self.line_connection(line);
        let removing = conn.clone();
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let token = token()?;
            let password = password.as_ref().map(|s| s.as_str());
            let conn = removing;
            if manager.line_windows(line) {
                log::info!(target: "agent", "removing conn={conn}");
                let stdout = manager.agent_script(line, fill(UNINSTALL_WINDOWS, &token), INSTALL_WAIT).await?;
                return uninstalled(&stdout, &token).map_err(AgentError::Failed);
            }
            log::info!(target: "agent", "uninstall preflight conn={conn}");
            let check = fill(
                r#"exec </dev/null
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
fail() { printf 'rokan-agent @TOKEN@ uninstall error %s\n' "$1"; exit 0; }
if [ "$(uname -s)" = Linux ] && [ -d /opt/rokan-agent/data ]; then
    command -v flock >/dev/null 2>&1 || fail missing_flock
    exec 9</opt/rokan-agent/data
    flock -n 9 || fail busy
fi
[ ! -e /etc/nginx/rokan/pending.json ] || fail pending_sites
[ ! -e /opt/rokan-agent/data/firewall/pending.json ] || fail pending
printf 'rokan-agent @TOKEN@ uninstall ready\n'"#,
                &token,
            );
            let ready = manager.root(line, &token, &check, password).await?;
            match answer(&ready, &token).as_deref() {
                Some(["uninstall", "ready"]) => {}
                Some(["uninstall", "error", word]) => return Err(AgentError::Failed(failure(word))),
                _ => return Err(AgentError::Failed(AgentFailure::Unknown)),
            }
            log::info!(target: "agent", "stopping sessions conn={conn}");
            let (_, exit) = manager
                .agent_exec(line, COMMAND, sh_input(&[fill(SESSIONS, &token).as_bytes()]), true, UNINSTALL_WAIT)
                .await?;
            match exit {
                Some(0) => {}
                Some(2) => return Err(AgentError::Failed(AgentFailure::Remove)),
                _ => return Err(AgentError::Failed(AgentFailure::Stop)),
            }
            log::info!(target: "agent", "removing conn={conn}");
            let stdout = manager.root(line, &token, &fill(UNINSTALL, &token), password).await?;
            uninstalled(&stdout, &token).map_err(AgentError::Failed)
        })
        .await
        .inspect(|_| log::info!(target: "agent", "uninstall complete conn={conn}"))
        .inspect_err(|e| {
            if let AgentError::Failed(reason) = e {
                log::error!(target: "agent", "uninstall failed reason={reason:?} conn={conn}");
            }
        })
    }

    pub async fn agent_upgrade(self: &Arc<Self>, line: Line, executable: Vec<u8>) -> Result<(), AgentError> {
        let conn = self.line_connection(line);
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let token = token()?;
            let sha256 = hex::encode(Sha256::digest(&executable));
            if manager.line_windows(line) {
                let path = manager.upload_windows(line, &token, &executable).await?;
                let result = manager.upgrade(line, shown_path(&path), sha256).await;
                manager.cleanup_windows(line, &path).await;
                return result;
            }
            let stdout = manager.upload(line, &token, AGENT_STEM, &executable).await?;
            let result = match uploaded(&stdout, &token, AGENT_STEM) {
                Ok(path) => manager.upgrade(line, path.to_owned(), sha256).await,
                Err(failure) => Err(AgentError::Failed(failure)),
            };
            manager.cleanup(line, &token, AGENT_STEM).await;
            result
        })
        .await
        .inspect(|_| log::info!(target: "agent", "upgrade complete conn={conn}"))
        .inspect_err(|e| {
            if let AgentError::Failed(reason) = e {
                log::error!(target: "agent", "upgrade failed reason={reason:?} conn={conn}");
            }
        })
    }

    async fn upgrade(&self, line: Line, path: String, sha256: String) -> Result<(), AgentError> {
        let body = serde_json::to_vec(&rokan_collect::Upgrade { sha256, path }).map_err(|_| AgentError::Failed(AgentFailure::Upload))?;
        let entry = self.held(line).await?;
        let unavailable = || AgentError::Failed(AgentFailure::Start);
        let conn = entry.connection;
        let mut link = timeout(DEADLINE, Link::connect(&entry, true))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
            .ok_or_else(unavailable)?;
        self.held(line).await?;
        log::info!(target: "agent", "requesting upgrade conn={conn}");
        let reply = link
            .ask(Request::Upgrade(body), INSTALL_WAIT)
            .await
            .map_err(|_| unavailable())?
            .map_err(|word| AgentError::Failed(failure(&word)))?;
        if !reply.is_empty() {
            return Err(unavailable());
        }
        log::info!(target: "agent", "waiting for restart conn={conn}");
        timeout(Duration::from_secs(if entry.transport.windows() { 60 } else { 10 }), async {
            let _ = link.stream.read(&mut [0]).await;
            loop {
                self.held(line).await?;
                if Link::open(&entry).await.is_ok() {
                    return Ok(());
                }
                sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .map_err(|_| unavailable())?
    }

    async fn upload(&self, line: Line, token: &Token, stem: &str, bytes: &[u8]) -> Result<String, AgentError> {
        if self.line_windows(line) {
            return Err(AgentError::Unsupported);
        }
        log::info!(target: "agent", "upload bytes={} conn={}", bytes.len(), self.line_connection(line));
        let input = [format!("{}\n", hex::encode(token)).as_bytes(), bytes].concat();
        let command = fill(UPLOAD, token).replace(STEM, stem);
        let sent = self.agent_exec(line, &command, input.into(), false, upload_wait(bytes.len())).await;
        if matches!(sent, Ok((_, exit)) if exit != Some(0)) || matches!(sent, Err(AgentError::Manager(ManagerError::CommandLimit(_)))) {
            self.cleanup(line, token, stem).await;
        }
        match sent? {
            (stdout, Some(0)) => Ok(stdout),
            _ => Err(AgentError::Failed(AgentFailure::Upload)),
        }
    }

    async fn probe_windows(&self, line: Line, token: &Token) -> Result<AgentProbe, AgentError> {
        let entry = self.held(line).await?;
        if login_shell(&entry).await.map_err(unopened)? == LoginShell::Other {
            return Err(AgentError::Failed(AgentFailure::UnsupportedShell));
        }
        let stdout = self.agent_script(line, fill(PROBE_WINDOWS, token), DEADLINE).await?;
        probed(&stdout, token).map_err(AgentError::Failed)
    }

    async fn agent_script(&self, line: Line, script: String, deadline: Duration) -> Result<String, AgentError> {
        let entry = self.held(line).await?;
        let command = powershell(login_shell(&entry).await.map_err(unopened)?);
        let (stdout, _) = self.agent_exec(line, &command, ps_input(&script), true, deadline).await?;
        Ok(stdout)
    }

    async fn upload_windows(&self, line: Line, token: &Token, bytes: &[u8]) -> Result<String, AgentError> {
        let failed = || AgentError::Failed(AgentFailure::Upload);
        let entry = self.held(line).await?;
        log::info!(target: "agent", "upload bytes={} conn={}", bytes.len(), entry.connection);
        let sftp = shared(&entry).await.map_err(|_| failed())?;
        let home = sftp.realpath(".").await.map_err(|_| failed())?;
        let path = format!("{}/{AGENT_STEM}.{}.exe", home.trim_end_matches('/'), hex::encode(token));
        let sending = async {
            let handle = sftp.create(&path, 0o600).await.ok()?;
            let sent = sftp.upload(&handle, 0, &mut &*bytes, &AtomicU64::new(0)).await;
            sftp.close(handle).await.ok()?;
            sent.ok()
        };
        if let Ok(Some(_)) = timeout(upload_wait(bytes.len()), sending).await {
            return Ok(path);
        }
        self.cleanup_windows(line, &path).await;
        Err(failed())
    }

    async fn cleanup_windows(&self, line: Line, path: &str) {
        if let Ok(entry) = self.held(line).await
            && let Ok(sftp) = shared(&entry).await
        {
            let _ = timeout(DEADLINE, sftp.remove(path)).await;
        }
    }

    async fn cleanup(&self, line: Line, token: &Token, stem: &str) {
        log::debug!(target: "agent", "cleanup conn={}", self.line_connection(line));
        let script = fill(CLEANUP, token).replace(STEM, stem);
        let _ = self.agent_exec(line, COMMAND, sh_input(&[script.as_bytes()]), true, DEADLINE).await;
    }

    async fn root(&self, line: Line, token: &Token, script: &str, password: Option<&str>) -> Result<String, AgentError> {
        let sudo = if password.is_some() { "sudo -k -S -p ''" } else { "sudo -k -n" };
        let operation = format!("/bin/sh -c {} sh \"$HOME\"", quote(script));
        let wrapper = format!(
            r#"read -r t && [ "$t" = {} ] || exit 1
export LC_ALL=C
set -- {operation}
if [ "$(id -u)" = 0 ]; then
    unset SUDO_UID SUDO_USER
    "$@"
else
    {sudo} "$@" 2>&1
fi"#,
            hex::encode(token)
        );
        let command = format!("/bin/sh -c {}", quote(&wrapper));
        let mut input = Zeroizing::new(format!("{}\n", hex::encode(token)).into_bytes());
        if let Some(secret) = password {
            if secret.contains(['\r', '\n', '\0']) {
                return Err(AgentError::Failed(AgentFailure::Password));
            }
            input.reserve_exact(secret.len() + 1);
            input.extend_from_slice(secret.as_bytes());
            input.push(b'\n');
        }
        let (stdout, exit) = self.agent_exec(line, &command, input, password.is_none(), INSTALL_WAIT).await?;
        if exit != Some(0) {
            return Err(AgentError::Failed(sudo_failure(&stdout)));
        }
        Ok(stdout)
    }

    pub(super) async fn agent_exec(
        &self,
        line: Line,
        command: &str,
        stdin: Zeroizing<Vec<u8>>,
        capture: bool,
        deadline: Duration,
    ) -> Result<(String, Option<u32>), AgentError> {
        let entry = self.held(line).await?;
        let id = random_uuid().map_err(|error| ManagerError::Profile(error.into()))?;
        let (events, received) = unbounded_channel();
        let conn = entry.connection;
        let mut forward = limited(events);
        let mut stderr = Vec::new();
        let mut exit = None;
        let started = std::time::Instant::now();
        let sink = Box::new(move |event| {
            match &event {
                ChannelEvent::Stderr(bytes) if capture => stderr.extend_from_slice(&bytes[..bytes.len().min(500 - stderr.len())]),
                ChannelEvent::ExitStatus(code) if exit.is_none() => exit = Some(*code),
                ChannelEvent::Closed(_) => {
                    let level = if exit.is_some_and(|code| code != 0) {
                        log::Level::Warn
                    } else {
                        log::Level::Debug
                    };
                    log::log!(target: "agent", level, "exec exit={} elapsed_ms={} stderr={:?} conn={conn}",
                        exit.map_or_else(|| "none".to_owned(), |code| code.to_string()), started.elapsed().as_millis(), String::from_utf8_lossy(&stderr));
                }
                _ => {}
            }
            forward(event);
        });
        let opened = entry
            .transport
            .open_session(ChannelOwner::Command(id), None, Some(command.to_owned()), sink)
            .await;
        let channel = match opened {
            Ok(channel) => channel,
            Err(error) => return Err(unopened(error)),
        };
        self.held(line).await?;
        self.finish(channel, received, Some(stdin), deadline).await.map_err(Into::into)
    }
}

fn unopened(error: ChannelError) -> AgentError {
    match error {
        ChannelError::Refused(_) => AgentError::Paused,
        ChannelError::Rejected(_) => AgentError::Unsupported,
        error => ManagerError::Channel(error).into(),
    }
}

fn upload_wait(length: usize) -> Duration {
    UPLOAD_WAIT + Duration::from_secs(length as u64 / (64 << 10))
}

fn uploaded<'a>(stdout: &'a str, token: &Token, stem: &str) -> Result<&'a str, AgentFailure> {
    let token = hex::encode(token);
    let prefix = format!("rokan-upload {token} ");
    let mut lines = stdout.lines().filter_map(|line| line.strip_prefix(&prefix));
    lines
        .next()
        .filter(|p| p.starts_with('/') && p.ends_with(&format!("/{stem}.{token}")) && !p.contains(char::is_control) && lines.next().is_none())
        .ok_or(AgentFailure::Upload)
}

fn token() -> Result<Token, ManagerError> {
    let mut token = [0; 8];
    getrandom::fill(&mut token).map_err(|_| ManagerError::Profile(VaultError::Rng.into()))?;
    Ok(token)
}

fn fill(text: &str, token: &Token) -> String {
    text.replace("@TRUST@", AGENT_TRUST)
        .replace("@RUN@", RUN_WINDOWS)
        .replace(TOKEN, &hex::encode(token))
}

fn answer<'a>(stdout: &'a str, token: &Token) -> Option<Vec<&'a str>> {
    let prefix = format!("rokan-agent {} ", hex::encode(token));
    let mut found = stdout.split('\n').filter_map(|line| line.strip_prefix(&prefix));
    let words = found.next()?;
    found.next().is_none().then(|| words.split_whitespace().collect())
}

fn sudo_failure(text: &str) -> AgentFailure {
    if text.contains("must have a tty") || text.contains("terminal is required") {
        AgentFailure::Tty
    } else if text.contains("not in the sudoers") || text.contains("not allowed to") || text.contains("may not run sudo") {
        AgentFailure::Sudoer
    } else if text.contains("incorrect password") || text.contains("Sorry, try again") || text.contains("no password was provided") {
        AgentFailure::Password
    } else {
        AgentFailure::Root
    }
}

fn failure(word: &str) -> AgentFailure {
    match word {
        "root" => AgentFailure::Root,
        "system" => AgentFailure::UnsupportedSystem,
        "blocked" => AgentFailure::Blocked,
        "init" => AgentFailure::NoInit,
        "foreign" => AgentFailure::Foreign,
        "file" => AgentFailure::Upload,
        "sum" => AgentFailure::Checksum,
        "exec" => AgentFailure::Execute,
        "start" | "pipe" => AgentFailure::Start,
        "stop" => AgentFailure::Stop,
        "remove" => AgentFailure::Remove,
        "older" => AgentFailure::Older,
        "busy" => AgentFailure::Busy,
        "pending" => AgentFailure::PendingFirewall,
        "pending_sites" => AgentFailure::PendingSites,
        "missing_flock" => AgentFailure::MissingFlock,
        _ => {
            log::error!(target: "agent", "unknown failure word={word:?}");
            AgentFailure::Unknown
        }
    }
}

fn installed(stdout: &str, token: &Token) -> Result<(), AgentFailure> {
    match answer(stdout, token).as_deref() {
        Some(["install", "ok"]) => Ok(()),
        Some(["install", "error", word]) => Err(failure(word)),
        _ => Err(AgentFailure::Unknown),
    }
}

fn uninstalled(stdout: &str, token: &Token) -> Result<(), AgentFailure> {
    match answer(stdout, token).as_deref() {
        Some(["uninstall", "ok"]) => Ok(()),
        Some(["uninstall", "error", word]) => Err(failure(word)),
        _ => Err(AgentFailure::Unknown),
    }
}

fn probed(stdout: &str, token: &Token) -> Result<AgentProbe, AgentFailure> {
    let words = answer(stdout, token).ok_or(AgentFailure::Unknown)?;
    let ["probe", os, arch, init, root, others, version, sum, ref state @ ..] = words[..] else {
        return Err(AgentFailure::Unknown);
    };
    let init = match (os, init) {
        ("Linux", "systemd") | ("Darwin", "launchd") | ("Windows", "service") => true,
        (_, "none") => false,
        _ => return Err(AgentFailure::Unknown),
    };
    let root = match root {
        "root" => RootAccess::Root,
        "sudo" => RootAccess::Sudo,
        "password" => RootAccess::Password,
        "none" => RootAccess::None,
        _ => return Err(AgentFailure::Unknown),
    };
    let others = others.parse().map_err(|_| AgentFailure::Unknown)?;
    let run = match state {
        ["absent"] | ["absent", "foreign"] if version == "-" && sum == "-" => AgentRun::Absent,
        ["denied"] => AgentRun::Denied,
        ["stopped"] => AgentRun::Stopped,
        ["running", protocol] if protocol.bytes().all(|b| b.is_ascii_digit()) => AgentRun::Running {
            protocol: protocol.parse().map_err(|_| AgentFailure::Unknown)?,
        },
        _ => return Err(AgentFailure::Unknown),
    };
    let (version, sum) = if run == AgentRun::Absent {
        (None, None)
    } else {
        rokan_collect::version(version).ok_or(AgentFailure::Unknown)?;
        let mut digest = [0; 32];
        hex::decode_to_slice(sum, &mut digest).map_err(|_| AgentFailure::Unknown)?;
        (Some(version.to_owned()), Some(digest))
    };
    let system = match os {
        "Linux" => Some(AgentSystem::Linux),
        "Darwin" => Some(AgentSystem::Mac),
        "Windows" => Some(AgentSystem::Windows),
        "none" => None,
        _ => return Err(AgentFailure::UnsupportedSystem),
    };
    let target = system.and_then(|system| {
        let arch = match arch {
            "x86_64" | "amd64" => AgentArch::X86_64,
            "aarch64" | "arm64" => AgentArch::Aarch64,
            _ => return None,
        };
        Some(AgentTarget { system, arch })
    });
    Ok(AgentProbe {
        target,
        init,
        root,
        others,
        version,
        sum,
        run,
        foreign: state == ["absent", "foreign"],
    })
}

#[cfg(test)]
pub(super) mod tests {
    use std::future::Future;
    use std::path::Path;

    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use rokan_ssh::Endpoint;
    use rokan_ssh_testkit::{ExecAnswers, ServerConfig, SftpConfig};
    use tokio::sync::watch;
    use tokio::time::timeout;

    use super::*;
    use crate::ssh::forward::tests::until;
    use crate::ssh::manager_tests::line;
    use crate::ssh::terminal::tests::Session;
    use crate::testing::{Fixture, WAIT, fast, fixture, server_key, windows};

    const TEST_TOKEN: Token = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];

    type Sent = (Vec<u8>, Vec<u8>);

    pub(crate) struct Answering {
        pub(crate) env: Fixture,
        pub(crate) answers: ExecAnswers,
        pub(crate) line: Line,
        _terminal: Session,
    }

    pub(crate) async fn answering(config: ServerConfig) -> Answering {
        let answers = ExecAnswers::new();
        let config = ServerConfig {
            exec_home: None,
            exec_answers: Some(answers.clone()),
            ..config
        };
        let env = bounded(fixture(config, false, fast())).await;
        if let Some(password) = env.server.exec_password() {
            env.vault.lock().unwrap().set_connection_password(env.id, Some(password)).unwrap();
        }
        let terminal = env.open().await;
        let line = line(&env.manager);
        Answering {
            env,
            answers,
            line,
            _terminal: terminal,
        }
    }

    pub(crate) async fn bounded<T>(call: impl Future<Output = T>) -> T {
        timeout(WAIT, call).await.expect("the call never returned")
    }

    pub(crate) fn distrust(env: &Fixture) {
        let endpoint = Endpoint {
            host: "127.0.0.1".to_owned(),
            port: env.server.port(),
        };
        env.manager.vault.lock().unwrap().remove_host_key(&endpoint, &server_key()).unwrap();
    }

    pub(crate) async fn arrived(answers: &ExecAnswers, n: usize, complete: impl Fn(&[u8]) -> bool) -> Sent {
        until(
            || answers.requests().get(n).is_some_and(|(_, stdin)| complete(stdin)),
            "the request never arrived whole",
        )
        .await;
        answers.requests()[n].clone()
    }

    fn whole(stdin: &[u8]) -> bool {
        stdin.ends_with(b"\nr\n")
    }

    fn token_in(template: &str, sent: &[u8]) -> String {
        let at = template.find(TOKEN).unwrap();
        let token = String::from_utf8(sent[at..at + 16].to_vec()).unwrap();
        assert!(token.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')), "{token}");
        token
    }

    async fn scripted<T: Send + 'static>(
        a: &Answering,
        template: &str,
        call: impl Future<Output = Result<T, AgentError>> + Send + 'static,
        reply: impl FnOnce(&str) -> String,
    ) -> Result<T, AgentError> {
        let n = a.answers.requests().len();
        let answer = a.answers.later();
        let running = tokio::spawn(call);
        let (command, script) = arrived(&a.answers, n, whole).await;
        let token = token_in(template, &script);
        assert_eq!(command, COMMAND.as_bytes());
        assert_eq!(String::from_utf8(script).unwrap(), template.replace(TOKEN, &token));
        answer(reply(&token).into_bytes(), 0);
        bounded(running).await.unwrap()
    }

    async fn probe(a: &Answering, reply: impl FnOnce(&str) -> String) -> Result<AgentProbe, AgentError> {
        let (manager, line) = (a.env.manager.clone(), a.line);
        scripted(a, &PROBE.replace("@TRUST@", AGENT_TRUST), async move { manager.agent_probe(line).await }, reply).await
    }

    fn failed<T: std::fmt::Debug>(result: Result<T, AgentError>) -> AgentFailure {
        match result {
            Err(AgentError::Failed(failure)) => failure,
            other => panic!("{other:?}"),
        }
    }

    async fn each(a: &Answering, line: Line) -> [AgentError; 3] {
        let manager = &a.env.manager;
        [
            bounded(manager.agent_probe(line)).await.unwrap_err(),
            bounded(manager.agent_install(line, b"agent".to_vec(), None)).await.unwrap_err(),
            bounded(manager.agent_uninstall(line, None)).await.unwrap_err(),
        ]
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn handshake_distinguishes_lower_higher_denied() {
        for (protocol, word, expected) in [
            (0, "", ManageFault::NeedsUpdate),
            (2, "", ManageFault::AppOutdated),
            (1, "denied", ManageFault::Denied),
            (1, "busy", ManageFault::Busy),
        ] {
            let home = tempfile::tempdir_in("/tmp").unwrap();
            let listener = tokio::net::UnixListener::bind(home.path().join("agent.sock")).unwrap();
            let a = answering(ServerConfig {
                streamlocal_root: Some(home.path().into()),
                ..Default::default()
            })
            .await;
            let entry = a.env.manager.held(a.line).await.unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = [0; b"agent.status 0\n".len()];
                stream.read_exact(&mut bytes).await.unwrap();
                let status = format!("protocol {protocol}\nversion 0.1.0\nnow 100\nepoch 1\nstep 10\n");
                let reply = if word.is_empty() {
                    format!("ok {}\n{status}", status.len())
                } else {
                    format!("error {word}\n")
                };
                stream.write_all(reply.as_bytes()).await.unwrap();
            });
            assert_eq!(bounded(Link::open(&entry)).await.err(), Some(expected));
            bounded(server).await.unwrap();
        }
    }

    #[cfg(unix)]
    async fn agent_link(config: ServerConfig, request: &'static [u8]) -> (Answering, Link, tokio::task::JoinHandle<()>) {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let listener = tokio::net::UnixListener::bind(home.path().join("agent.sock")).unwrap();
        let a = answering(ServerConfig {
            streamlocal_root: Some(home.path().into()),
            ..config
        })
        .await;
        let entry = bounded(a.env.manager.held(a.line)).await.unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let protocol = rokan_collect::PROTOCOL;
            let status = format!("protocol {protocol}\nversion 0.1.0\nnow 100\nepoch 1\nstep 10\n");
            for (line, body) in [(b"agent.status 0\n".as_slice(), status.as_str()), (request, "sample")] {
                let mut bytes = vec![0; line.len()];
                stream.read_exact(&mut bytes).await.unwrap();
                assert_eq!(bytes, line);
                stream.write_all(format!("ok {}\n{body}", body.len()).as_bytes()).await.unwrap();
            }
        });
        let link = bounded(Link::open(&entry)).await.unwrap();
        (a, link, server)
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn link_opens_fixed_socket() {
        use rokan_collect::manage::{ManageRequest, Scope};

        let (a, mut link, server) = agent_link(ServerConfig::default(), b"manage.service_list 16\n{\"scope\":\"user\"}").await;
        assert_eq!(a.env.server.streamlocals(), ["/opt/rokan-agent/agent.sock"]);
        let oversized = Request::Upgrade(vec![0; 1_048_577]);
        assert_eq!(link.ask(oversized, WAIT).await.unwrap(), Err("invalid".to_owned()));
        let manage = ManageRequest::ServiceList { scope: Scope::User }.encode().unwrap();
        assert_eq!(link.ask(manage, WAIT).await.unwrap(), Ok(b"sample".to_vec()));
        bounded(server).await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn windows_reaches_the_agent_through_exec() {
        let (a, mut link, server) = agent_link(windows(ServerConfig::default()), b"monitor.reading 0\n").await;
        assert!(a.env.manager.line_windows(a.line));
        assert_eq!(link.ask(Request::Reading, WAIT).await.unwrap(), Ok(b"sample".to_vec()));
        bounded(server).await.unwrap();
        assert_eq!(a.env.server.commands(), [br#"cmd /c "C:\Program Files\Rokan Agent\rokan-agent.exe" connect"#]);
        assert!(a.env.server.streamlocals().is_empty());
        assert!(a.answers.requests().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn linux_never_execs_for_the_agent() {
        let (a, mut link, server) = agent_link(ServerConfig::default(), b"monitor.reading 0\n").await;
        assert!(!a.env.manager.line_windows(a.line));
        assert!(link.ask(Request::Reading, WAIT).await.unwrap().is_ok());
        bounded(server).await.unwrap();
        assert!(a.env.server.commands().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_connect_that_ends_is_no_agent() {
        let a = answering(windows(ServerConfig::default())).await;
        let entry = bounded(a.env.manager.held(a.line)).await.unwrap();
        assert!(matches!(bounded(Link::if_present(&entry)).await, Ok(None)));
        assert_eq!(a.env.server.commands().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_full_server_is_unavailable_not_absent() {
        let a = answering(windows(ServerConfig {
            max_sessions: Some(1),
            ..Default::default()
        }))
        .await;
        let entry = bounded(a.env.manager.held(a.line)).await.unwrap();
        assert_eq!(bounded(Link::if_present(&entry)).await.err(), Some(ManageFault::Unavailable));
        assert!(a.env.server.commands().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn profile_noise_before_the_first_reply_is_skipped() {
        for (noise, status, expected) in [
            ("Welcome\r\nerror: no module\r\n\r\n".to_owned(), true, None),
            (format!("{}\n", "x".repeat(99)).repeat(52), true, Some(ManageFault::Unavailable)),
            ("Loading\r\n".to_owned(), false, Some(ManageFault::Unavailable)),
        ] {
            let home = tempfile::tempdir_in("/tmp").unwrap();
            let listener = tokio::net::UnixListener::bind(home.path().join("agent.sock")).unwrap();
            let a = answering(windows(ServerConfig {
                streamlocal_root: Some(home.path().into()),
                ..Default::default()
            }))
            .await;
            let entry = bounded(a.env.manager.held(a.line)).await.unwrap();
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let text = format!("protocol {}\nversion 0.1.0\nnow 100\nepoch 1\nstep 10\n", rokan_collect::PROTOCOL);
                let reply = if status { format!("ok {}\n{text}", text.len()) } else { String::new() };
                stream.write_all(format!("{noise}{reply}").as_bytes()).await.unwrap();
                let _ = stream.read_to_end(&mut Vec::new()).await;
            });
            assert_eq!(bounded(Link::open(&entry)).await.err(), expected);
            bounded(server).await.unwrap();
        }
    }

    async fn uploading(a: &Answering, reply: impl FnOnce(&str) -> String, exit: u32) -> (Result<Upload, AgentError>, Sent, String) {
        let answer = a.answers.later();
        let (manager, line, n) = (a.env.manager.clone(), a.line, a.answers.requests().len());
        let call = tokio::spawn(async move { manager.upload_file(line, b"package".as_slice().into()).await });
        let sent = arrived(&a.answers, n, |stdin| stdin.ends_with(b"package")).await;
        let token = String::from_utf8(sent.1[..16].to_vec()).unwrap();
        answer(reply(&token).into_bytes(), exit);
        (bounded(call).await.unwrap(), sent, token)
    }

    fn removes(sent: &Sent, token: &str) -> bool {
        sent.0 == COMMAND.as_bytes()
            && String::from_utf8(sent.1.clone())
                .unwrap()
                .contains(&format!("rm -f \"$HOME/.rokan-plugin.new.{token}\""))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn plugin_upload_uses_its_own_name() {
        let a = answering(ServerConfig::default()).await;
        let (upload, (command, stdin), token) = uploading(&a, |t| format!("rokan-upload {t} /home/u/.rokan-plugin.new.{t}\n"), 0).await;
        let upload = upload.unwrap();
        assert_eq!(
            (upload.path.as_str(), hex::encode(upload.token)),
            (&*format!("/home/u/.rokan-plugin.new.{token}"), token.clone())
        );
        assert_eq!(stdin, format!("{token}\npackage").into_bytes());
        let command = String::from_utf8(command).unwrap();
        assert!(
            command.contains(&format!("f=\"$HOME/.rokan-plugin.new.{token}\"")) && command.contains("umask 077"),
            "{command}"
        );
        assert!(!command.contains("rokan-agent") && !command.contains('@'), "{command}");
        assert_eq!(a.answers.requests().len(), 1);
        bounded(a.env.manager.remove_upload(a.line, &upload)).await;
        assert!(removes(&a.answers.requests()[1], &token));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn upload_reply_is_checked() {
        let a = answering(ServerConfig::default()).await;
        let good = |t: &str| format!("rokan-upload {t} /home/u/.rokan-plugin.new.{t}\n");
        assert!(uploading(&a, |t| format!("Welcome\nrokan-upload other /x\n{}", good(t)), 0).await.0.is_ok());
        type Reply = Box<dyn Fn(&str) -> String>;
        let bad: [(&str, Reply); 7] = [
            ("nothing", Box::new(|_| String::new())),
            ("other path", Box::new(|t| format!("rokan-upload {t} /etc/passwd\n"))),
            ("agent's name", Box::new(|t| format!("rokan-upload {t} /home/u/.rokan-agent.new.{t}\n"))),
            ("longer name", Box::new(|t| format!("rokan-upload {t} /home/u/x.rokan-plugin.new.{t}\n"))),
            ("two lines", Box::new(move |t| good(t).repeat(2))),
            (
                "control character",
                Box::new(|t| format!("rokan-upload {t} /home/\u{1b}/.rokan-plugin.new.{t}\n")),
            ),
            ("relative", Box::new(|t| format!("rokan-upload {t} home/.rokan-plugin.new.{t}\n"))),
        ];
        for (name, reply) in bad {
            let (result, _, token) = uploading(&a, reply, 0).await;
            assert_eq!(failed(result), AgentFailure::Upload, "{name}");
            assert!(removes(a.answers.requests().last().unwrap(), &token), "{name}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_upload_is_removed() {
        let a = answering(ServerConfig::default()).await;
        let (result, _, token) = uploading(&a, |t| format!("rokan-upload {t} /home/u/.rokan-plugin.new.{t}\n"), 1).await;
        assert_eq!(failed(result), AgentFailure::Upload);
        assert_eq!(a.answers.requests().len(), 2);
        assert!(removes(&a.answers.requests()[1], &token));
    }

    #[test]
    fn deadline_grows_with_size() {
        assert_eq!([0, 65535, 65536, 16 << 20].map(|n| upload_wait(n).as_secs()), [60, 60, 61, 316]);
    }

    #[test]
    fn install_answers_parse() {
        let parse = |words: &str| installed(&format!("rokan-agent 0123456789abcdef install {words}\n"), &TEST_TOKEN);
        assert!(parse("ok").is_ok());
        assert!(parse("ok cron").is_err());
        assert_eq!(parse("error sum"), Err(AgentFailure::Checksum));
    }

    #[test]
    fn probe_parses_fields_and_distinguishes_foreign_installations() {
        let parse = |words: &str| probed(&format!("rokan-agent 0123456789abcdef probe {words}\n"), &TEST_TOKEN);
        let digest = "ab".repeat(32);
        assert_eq!(
            parse(&format!("Darwin arm64 launchd password 2 0.1.0 {digest} running 1")).unwrap(),
            AgentProbe {
                target: Some(AgentTarget {
                    system: AgentSystem::Mac,
                    arch: AgentArch::Aarch64
                }),
                init: true,
                root: RootAccess::Password,
                others: 2,
                version: Some("0.1.0".into()),
                sum: Some([0xab; 32]),
                foreign: false,
                run: AgentRun::Running { protocol: 1 }
            }
        );
        let absent = parse("Linux x86_64 none none 0 - - absent").unwrap();
        assert!(!absent.init);
        assert_eq!(absent.run, AgentRun::Absent);
        assert_eq!(absent.target.unwrap().arch, AgentArch::X86_64);
        assert_eq!(
            parse(&format!("Linux aarch64 systemd sudo 1 0.1.0 {digest} denied")).unwrap().run,
            AgentRun::Denied
        );
        assert_eq!(
            parse(&format!("Darwin x86_64 launchd root 0 0.1.0 {digest} stopped")).unwrap().run,
            AgentRun::Stopped
        );
        for bad in [
            "Linux x86_64 none none 0 - - running",
            "Linux x86_64 launchd sudo 0 - - absent",
            "Darwin arm64 launchd root 0 0.1.0 bad stopped",
            "Linux x86_64 systemd root -1 - - absent",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }

        let probe = parse("Linux x86_64 systemd root 0 - - absent foreign").unwrap();
        assert_eq!(probe.run, AgentRun::Absent);
        assert_eq!(probe.version, None);
        assert!(probe.foreign);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pending_preflight_precedes_session_cleanup() {
        let a = answering(ServerConfig::default()).await;
        let answer = a.answers.later();
        let (manager, line) = (a.env.manager.clone(), a.line);
        let call = tokio::spawn(async move { manager.agent_uninstall(line, None).await });
        let (cmd, input) = arrived(&a.answers, 0, |stdin| !stdin.is_empty()).await;
        let cmd = String::from_utf8(cmd).unwrap();
        assert!(cmd.contains("/opt/rokan-agent/data/firewall/pending.json"));
        assert!(cmd.contains("/etc/nginx/rokan/pending.json"));
        assert!(cmd.contains("flock -n 9"));
        assert!(cmd.contains("command -v flock") && cmd.contains("missing_flock") && cmd.contains("pending_sites"));
        let token = std::str::from_utf8(&input).unwrap().trim();
        answer(format!("rokan-agent {token} uninstall error pending\n").into_bytes(), 0);
        assert_eq!(failed(bounded(call).await.unwrap()), AgentFailure::PendingFirewall);
        assert_eq!(a.answers.requests().len(), 1);
    }

    #[test]
    fn uninstall_rechecks_pending_and_stops_before_removal() {
        let stop = UNINSTALL.find("systemctl stop").unwrap();
        assert!(UNINSTALL[..stop].contains("/etc/nginx/rokan/pending.json"));
        assert!(UNINSTALL[stop..].contains("/etc/nginx/rokan/pending.json"));
        assert!(stop < UNINSTALL.rfind("pending.json").unwrap());
        assert!(UNINSTALL.rfind("pending.json").unwrap() < UNINSTALL.find("systemctl disable").unwrap());

        let (_, stop) = UNINSTALL.split_once("fail foreign\nfi\n").unwrap();
        for command in ["systemctl stop rokan-agent", "launchctl bootout system/dev.rokan.agent"] {
            assert!(stop.find(command).unwrap() < stop.find("rm -f \"$service\"").unwrap());
        }
        assert!(stop.contains("status") && stop.contains("fail stop"));
    }

    #[test]
    fn install_protects_children_and_guards_staging_and_replacement() {
        assert!(INSTALL.find("pending.json").unwrap() < INSTALL.find("systemctl stop").unwrap());
        assert!(INSTALL.rfind("pending.json").unwrap() < INSTALL.find("mv -f \"$new\"").unwrap());
        assert!(INSTALL.contains("fail pending"));
        let stop = INSTALL.find("systemctl stop").unwrap();
        let publish = INSTALL.find("mv -f \"$new\"").unwrap();
        assert!(INSTALL[..stop].contains("flock -n 9"));
        assert!(INSTALL[..stop].contains("/etc/nginx/rokan/pending.json"));
        assert!(INSTALL[stop..publish].contains("fail pending_sites"));
        assert!(INSTALL[stop..publish].contains("systemctl start rokan-agent"));
        assert!(INSTALL[..stop].contains("sync \"$new\" || fail file"));
        let linux = INSTALL[publish..].split_once("elif [ \"$bootstrap\" = yes ]").unwrap().0;
        assert_eq!(linux.matches("fail start").count(), 5);
        assert_eq!(linux.matches("{ resume; fail start; }").count(), 5);

        let service = INSTALL.split_once("[Service]\n").unwrap().1.split_once("[Install]").unwrap().0;
        assert!(service.lines().any(|line| line == "KillMode=mixed"));
        assert!(service.lines().any(|line| line == "TimeoutStopSec=30min"));

        let create = INSTALL.find("( : > \"$new\" )").unwrap();
        for check in ["stat -f %m", "stat -c %Y", "-gt 600", "rm -f \"$new\""] {
            assert!(INSTALL[..create].contains(check), "{check}");
        }
    }

    #[test]
    fn failure_maps_busy_and_pending() {
        assert_eq!(failure("busy"), AgentFailure::Busy);
        assert_eq!(failure("pending"), AgentFailure::PendingFirewall);
        assert_eq!(failure("pending_sites"), AgentFailure::PendingSites);
        assert_eq!(failure("missing_flock"), AgentFailure::MissingFlock);
        for script in [INSTALL, UNINSTALL] {
            assert!(script.find("command -v flock").unwrap() < script.find("flock -n 9").unwrap());
            for reason in ["busy", "pending", "pending_sites", "missing_flock"] {
                assert!(script.contains(&format!("fail {reason}")));
            }
        }
        let check = UNINSTALL.find("pending.json").unwrap();
        assert!(UNINSTALL.find("trusted_agent || fail foreign").unwrap() < check);
        assert!(check < UNINSTALL.find("systemctl stop").unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn uninstall_checks_the_shell_before_sessions() {
        for pass in [None, Some(Zeroizing::new("fixture".to_owned()))] {
            let a = answering(ServerConfig::default()).await;
            let answer = a.answers.later();
            let (manager, line) = (a.env.manager.clone(), a.line);
            let call = tokio::spawn(async move { manager.agent_uninstall(line, pass).await });
            let (command, _) = arrived(&a.answers, 0, |stdin| !stdin.is_empty()).await;
            answer(b"not allowed to execute".to_vec(), 1);
            assert!(String::from_utf8(command).unwrap().contains("set -- /bin/sh -c"));
            assert_eq!(failed(bounded(call).await.unwrap()), AgentFailure::Sudoer);
            assert_eq!(a.answers.requests().len(), 1);
        }
    }

    #[test]
    fn mac_uses_a_marked_daemon_and_restarts_a_stopped_agent() {
        assert!(INSTALL.contains("<key>StandardErrorPath</key><string>/opt/rokan-agent/agent.log</string>"));
        assert!(UNINSTALL.contains("rm -rf /opt/rokan-agent || fail remove"));
        for script in [INSTALL, UNINSTALL] {
            assert!(script.contains("/Library/LaunchDaemons/dev.rokan.agent.plist"));
            assert!(script.contains("<!-- rokan-agent managed -->"));
            assert!(script.contains("launchctl bootout system/dev.rokan.agent"));
        }
        assert!(INSTALL.find("launchctl bootout").unwrap() < INSTALL.find("launchctl bootstrap system").unwrap());
        for text in [
            "<key>RunAtLoad</key><true/>",
            "<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>",
            "<string>/opt/rokan-agent/bin/rokan-agent</string><string>run</string>",
            "shasum -a 256",
        ] {
            assert!(INSTALL.contains(text));
        }

        assert!(INSTALL.contains("elif ! \"$a\" status"));
        assert!(INSTALL.contains("launchctl kickstart system/dev.rokan.agent || fail start"));
        assert!(INSTALL.find("launchctl bootstrap system").unwrap() < INSTALL.find("launchctl kickstart").unwrap());
    }

    #[test]
    fn sudo_errors_are_classified() {
        for (text, failure) in [
            ("Sorry, try again.\nsudo: 1 incorrect password attempt", AgentFailure::Password),
            ("plain is not in the sudoers file. This incident will be reported.", AgentFailure::Sudoer),
            ("sudo: sorry, you must have a tty to run sudo", AgentFailure::Tty),
        ] {
            assert_eq!(sudo_failure(text), failure);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn password_never_appears_in_command_or_errors() {
        let a = answering(ServerConfig::default()).await;
        let answer = a.answers.later();
        let (manager, line) = (a.env.manager.clone(), a.line);
        let secret = "test-only $' sample";
        let call = tokio::spawn(async move { manager.agent_uninstall(line, Some(Zeroizing::new(secret.into()))).await });
        let (cmd, stdin) = arrived(&a.answers, 0, |input| input.ends_with(b"sample\n")).await;
        let command = String::from_utf8(cmd).unwrap();
        assert!(!command.contains(secret));
        assert!(command.contains("sudo -k -S"));
        assert!(stdin.ends_with(format!("{secret}\n").as_bytes()));
        answer(format!("sudo: 1 incorrect password attempt\n{secret}").into_bytes(), 1);
        let error = bounded(call).await.unwrap().unwrap_err();
        assert!(!format!("{error:?}").contains(secret));
        assert!(matches!(error, AgentError::Failed(AgentFailure::Password)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_one_matching_probe_line_counts() {
        let a = answering(ServerConfig::default()).await;
        let result = probe(&a, |t| {
            format!("noise\nrokan-agent wrong probe\nrokan-agent {t} probe Linux x86_64 systemd root 0 - - absent\n")
        })
        .await
        .unwrap();
        assert_eq!(result.root, RootAccess::Root);
        assert_eq!(
            failed(probe(&a, |t| format!("rokan-agent {t} probe Linux x86_64 systemd root 0 - - absent\n").repeat(2)).await),
            AgentFailure::Unknown
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn locked_lost_and_distrusted_lines_open_nothing() {
        let a = answering(ServerConfig::default()).await;
        let opens = a.env.server.session_opens();
        a.env.manager.set_locked(true);
        for error in each(&a, a.line).await {
            assert!(matches!(error, AgentError::Manager(ManagerError::Locked)), "{error:?}");
        }
        assert_eq!((a.env.server.session_opens(), a.answers.requests()), (opens, vec![]));
        a.env.manager.set_locked(false);
        for line in [Line(a.line.0 + 1), a.line] {
            if line == a.line {
                distrust(&a.env);
            }
            for error in each(&a, line).await {
                assert!(
                    matches!(error, AgentError::Manager(ManagerError::Channel(ChannelError::TransportLost))),
                    "{error:?}"
                );
            }
        }
        assert_eq!((a.env.server.session_opens(), a.answers.requests()), (opens, vec![]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn trust_lost_after_the_open_writes_nothing() {
        for (second, lock) in [(false, false), (false, true), (true, false), (true, true)] {
            let (gate, held) = watch::channel(true);
            let config = ServerConfig {
                open_gate: Some(held),
                ..ServerConfig::default()
            };
            let a = answering(config).await;
            let opens = a.env.server.session_opens();
            let upload = a.answers.later();
            if !second {
                gate.send_replace(false);
            }
            let (manager, line) = (a.env.manager.clone(), a.line);
            let running = tokio::spawn(async move { manager.agent_install(line, b"agent".to_vec(), None).await });
            if second {
                arrived(&a.answers, 0, |stdin| stdin.len() == 22).await;
                gate.send_replace(false);
                upload(Vec::new(), 0);
            }
            let step = opens + 1 + usize::from(second);
            until(|| a.env.server.session_opens() == step, "the step's channel never opened").await;
            if lock {
                a.env.manager.set_locked(true);
            } else {
                distrust(&a.env);
            }
            gate.send_replace(true);
            let error = bounded(running).await.unwrap().unwrap_err();
            let expected = match lock {
                true => matches!(error, AgentError::Manager(ManagerError::Locked)),
                false => matches!(error, AgentError::Manager(ManagerError::Channel(ChannelError::TransportLost))),
            };
            assert!(expected, "second {second}, lock {lock}: {error:?}");
            let sent = a.answers.requests();
            assert_eq!(sent.len(), 1 + usize::from(second), "second {second}, lock {lock}");
            assert_eq!(sent.last().unwrap().1, Vec::<u8>::new(), "second {second}, lock {lock}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_session_is_paused() {
        let config = ServerConfig {
            max_sessions: Some(1),
            ..ServerConfig::default()
        };
        let a = answering(config).await;
        let opens = a.env.server.session_opens();
        for error in each(&a, a.line).await {
            assert!(matches!(error, AgentError::Paused), "{error:?}");
        }
        assert_eq!((a.env.server.session_opens(), a.answers.requests()), (opens + 3, vec![]));
        let entry = bounded(a.env.manager.held(a.line)).await.unwrap();
        assert_eq!(entry.collect.lock().unwrap().until, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rejected_exec_is_unsupported() {
        let config = ServerConfig {
            reject_exec: true,
            ..ServerConfig::default()
        };
        let a = answering(config).await;
        for error in each(&a, a.line).await {
            assert!(matches!(error, AgentError::Unsupported), "{error:?}");
        }
    }

    pub(crate) async fn windows_host(home: &Path, config: ServerConfig) -> Answering {
        let sftp = SftpConfig {
            mount: Some("/C:/Users/O'Brien".into()),
            ..SftpConfig::new(home.to_owned())
        };
        let config = ServerConfig { sftp: Some(sftp), ..config };
        let a = answering(windows(config)).await;
        a.answers.push("Windows_NT$PSHOME\r\n");
        a
    }

    pub(crate) fn sent(stdin: &[u8]) -> Vec<u8> {
        stdin.strip_suffix(b"\n.\n").and_then(|script| STANDARD.decode(script).ok()).unwrap_or_default()
    }

    async fn native<T: Send + 'static>(
        a: &Answering,
        call: impl Future<Output = Result<T, AgentError>> + Send + 'static,
        during: impl FnOnce(&str, &str),
        reply: impl FnOnce(&str) -> String,
    ) -> Result<T, AgentError> {
        let n = a.answers.requests().len().max(1);
        let answer = a.answers.later();
        let running = tokio::spawn(call);
        let (command, script) = arrived(&a.answers, n, |stdin| sent(stdin).ends_with(b"\nexit 0\n")).await;
        assert!(command.starts_with(b"powershell -NoProfile "));
        let script = String::from_utf8(sent(&script)).unwrap();
        for placeholder in ["@RUN@", TOKEN, SUM, "@SDDL@", "@FILE@"] {
            assert!(!script.contains(placeholder), "{script}");
        }
        let token = script.split_once("rokan-agent ").unwrap().1[..16].to_owned();
        during(&script, &token);
        answer(reply(&token).into_bytes(), 0);
        bounded(running).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn windows_probe_lines_parse() {
        let home = tempfile::tempdir().unwrap();
        let a = windows_host(home.path(), ServerConfig::default()).await;
        let digest = "ab".repeat(32);
        let target = |arch| {
            Some(AgentTarget {
                system: AgentSystem::Windows,
                arch,
            })
        };
        for (words, target, init, root, run, foreign) in [
            (
                format!("Windows x86_64 service root 0 0.1.0 {digest} running 1"),
                target(AgentArch::X86_64),
                true,
                RootAccess::Root,
                AgentRun::Running { protocol: 1 },
                false,
            ),
            (
                format!("Windows x86_64 service root 0 0.1.0 {digest} stopped"),
                target(AgentArch::X86_64),
                true,
                RootAccess::Root,
                AgentRun::Stopped,
                false,
            ),
            (
                format!("Windows x86_64 service none 0 0.1.0 {digest} denied"),
                target(AgentArch::X86_64),
                true,
                RootAccess::None,
                AgentRun::Denied,
                false,
            ),
            (
                "Windows x86_64 service root 0 - - absent".into(),
                target(AgentArch::X86_64),
                true,
                RootAccess::Root,
                AgentRun::Absent,
                false,
            ),
            (
                "Windows x86_64 service root 0 - - absent foreign".into(),
                target(AgentArch::X86_64),
                true,
                RootAccess::Root,
                AgentRun::Absent,
                true,
            ),
            (
                "Windows aarch64 service root 0 - - absent".into(),
                target(AgentArch::Aarch64),
                true,
                RootAccess::Root,
                AgentRun::Absent,
                false,
            ),
            (
                "none x86_64 none root 0 - - absent".into(),
                None,
                false,
                RootAccess::Root,
                AgentRun::Absent,
                false,
            ),
        ] {
            let (manager, line) = (a.env.manager.clone(), a.line);
            let reply = |token: &str| format!("Loading profile\r\nrokan-agent {token} probe {words}\r\n");
            let probe = native(&a, async move { manager.agent_probe(line).await }, |_, _| {}, reply).await.unwrap();
            assert_eq!(
                (probe.target, probe.init, probe.root, probe.run, probe.foreign),
                (target, init, root, run, foreign),
                "{words}"
            );
            assert_eq!(probe.sum.is_some(), run != AgentRun::Absent);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn other_login_shells_have_no_agent() {
        let a = answering(windows(ServerConfig::default())).await;
        a.answers.push("%OS%\n");
        let refused = bounded(a.env.manager.agent_probe(a.line)).await.unwrap_err();
        assert!(matches!(refused, AgentError::Failed(AgentFailure::UnsupportedShell)), "{refused:?}");
        assert_eq!(a.answers.requests().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn windows_install_uploads_then_verifies_in_place() {
        let home = tempfile::tempdir().unwrap();
        let a = windows_host(home.path(), ServerConfig::default()).await;
        let agent = b"a new agent".repeat(10_000);
        for (answer, expected) in [("ok", None), ("error sum", Some(AgentFailure::Checksum))] {
            let (manager, line, bytes) = (a.env.manager.clone(), a.line, agent.clone());
            let during = |script: &str, token: &str| {
                let name = format!(".rokan-agent.new.{token}.exe");
                assert_eq!(std::fs::read(home.path().join(&name)).unwrap(), agent);
                assert!(script.contains(&format!(r"'C:\Users\O''Brien\{name}'")), "{script}");
                assert!(script.contains(&hex::encode(Sha256::digest(&agent))));
                assert!(script.contains(rokan_collect::agent::WINDOWS_PROGRAM_SDDL));
            };
            let reply = |token: &str| format!("rokan-agent {token} install {answer}\r\n");
            let result = native(&a, async move { manager.agent_install(line, bytes, None).await }, during, reply).await;
            assert_eq!(result.map_err(|error| failed(Err::<(), _>(error))).err(), expected);
            assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_windows_upload_runs_nothing_and_leaves_nothing() {
        let home = tempfile::tempdir().unwrap();
        let a = windows_host(home.path(), ServerConfig::default()).await;
        a.env.server.sftp().fail("write", 1);
        assert_eq!(
            failed(bounded(a.env.manager.agent_install(a.line, b"agent".to_vec(), None)).await),
            AgentFailure::Upload
        );
        assert!(a.answers.requests().is_empty());
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    }

    #[test]
    fn windows_install_failures_map() {
        for (word, expected) in [
            ("root", AgentFailure::Root),
            ("system", AgentFailure::UnsupportedSystem),
            ("file", AgentFailure::Upload),
            ("sum", AgentFailure::Checksum),
            ("blocked", AgentFailure::Blocked),
            ("exec", AgentFailure::Execute),
            ("start", AgentFailure::Start),
            ("pipe", AgentFailure::Start),
            ("older", AgentFailure::Older),
            ("busy", AgentFailure::Busy),
            ("foreign", AgentFailure::Foreign),
            ("unknown", AgentFailure::Unknown),
            ("else", AgentFailure::Unknown),
        ] {
            let stdout = format!("noise\r\nrokan-agent 0123456789abcdef install error {word}\r\n");
            assert_eq!(installed(&stdout, &TEST_TOKEN), Err(expected), "{word}");
        }
        assert_eq!(installed("noise\r\n", &TEST_TOKEN), Err(AgentFailure::Unknown));
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn windows_upgrade_names_a_native_path() {
        let (home, sockets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let listener = tokio::net::UnixListener::bind(sockets.path().join("agent.sock")).unwrap();
        let config = ServerConfig {
            streamlocal_root: Some(sockets.path().to_owned()),
            ..ServerConfig::default()
        };
        let a = windows_host(home.path(), config).await;
        let (manager, line) = (a.env.manager.clone(), a.line);
        let upgrading = tokio::spawn(async move { manager.agent_upgrade(line, b"newer".to_vec()).await });
        let status = b"protocol 1\nversion 0.1.0\nnow 1\nepoch 1\nstep 10\n";
        let greet = [format!("ok {}\n", status.len()).as_bytes(), status].concat();
        let mut stream = bounded(listener.accept()).await.unwrap().0;
        let mut line_read = [0; 15];
        stream.read_exact(&mut line_read).await.unwrap();
        stream.write_all(&greet).await.unwrap();
        let mut request = vec![0; 1024];
        let mut length = 0;
        let body = loop {
            length += bounded(stream.read(&mut request[length..])).await.unwrap();
            let text = std::str::from_utf8(&request[..length]).unwrap();
            if let Some((_, body)) = text.split_once('\n').filter(|(_, body)| body.ends_with('}')) {
                break serde_json::from_str::<rokan_collect::Upgrade>(body).unwrap();
            }
        };
        let name = body.path.strip_prefix(r"C:\Users\O'Brien\").unwrap();
        assert_eq!(std::fs::read(home.path().join(name)).unwrap(), b"newer");
        stream.write_all(b"ok 0\n").await.unwrap();
        drop(stream);
        let mut stream = bounded(listener.accept()).await.unwrap().0;
        stream.read_exact(&mut line_read).await.unwrap();
        stream.write_all(&greet).await.unwrap();
        bounded(upgrading).await.unwrap().unwrap();
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
        assert!(a.answers.requests().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn windows_uninstall_sends_one_script() {
        let home = tempfile::tempdir().unwrap();
        let a = windows_host(home.path(), ServerConfig::default()).await;
        for (answer, expected) in [("ok", None), ("error stop", Some(AgentFailure::Stop))] {
            let before = a.answers.requests().len();
            let (manager, line) = (a.env.manager.clone(), a.line);
            let reply = |token: &str| format!("rokan-agent {token} uninstall {answer}\r\n");
            let result = native(&a, async move { manager.agent_uninstall(line, None).await }, |_, _| {}, reply).await;
            assert_eq!(result.map_err(|error| failed(Err::<(), _>(error))).err(), expected);
            assert_eq!(a.answers.requests().len() - before, 1 + usize::from(before == 0));
        }
    }
}
