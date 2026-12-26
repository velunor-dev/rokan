//! Never forward backend diagnostics or remote output into the audit log. Replace put
//! and upload arguments with an allowlist even on denied and malformed requests. The digest covers
//! decoded bytes. A temporary upload is published only after it is synced, where the
//! server can, and closed. Without an answer to the rename, the target may be either file.
//! An upload goes where a link points and replaces only regular files. As in the file panel, they keep their
//! permissions, and their owner and group where the server allows it. A new file gets 0644 less the umask of
//! the server. Windows has none of these.
//! Cancellation drops the handle and schedules best-effort cleanup on the same session.
//! Keep injected values separate from the audited arguments. Only the script on stdin
//! contains exports. Mask both output buffers before truncation, longest values first.
//! shortcut: a value split across capture buffers may survive, use a streaming matcher
//! if redaction across buffer boundaries becomes required.
//! shortcut: an upload cut off by quitting Rokan or by a lost connection leaves its .rokan-* file on
//! the server, remove those of earlier runs if they pile up.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rokan_core::connections::ConnectionError;
use rokan_core::platform_secrets::PlatformSecret;
use rokan_core::ssh::{
    AuthError, ChannelError, CollectError, CommandEnd, CommandLimit, ConnectError, ConnectionManager, CopyError, DockerError, ExecSpec, Extension, Kind,
    ManagerError, Mode::Unattended, Sftp, SftpError, destination, log_text, ps_quote, settle, split_remote, windows_path, windows_writable,
};
use rokan_core::vault::open::random_uuid;
use rokan_tools_proto::{
    ErrorCode::{self, *},
    ToolName::{self, *},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncRead;
use zeroize::{Zeroize, Zeroizing};

use crate::desktop;
use crate::limits::{ENTRIES, FILE_BYTES, STREAM_BYTES};
use crate::resolve::Target;

pub fn secrets(available: Vec<PlatformSecret>) -> Value {
    Value::Array(
        available
            .into_iter()
            .map(|s| json!({"name":s.name,"platform":s.platform,"vars":s.vars,"note":s.note}))
            .collect(),
    )
}

pub enum Output {
    Json(Value),
    SecretEnv(Vec<(String, Zeroizing<String>)>),
}

impl Output {
    pub fn into_json(self) -> Value {
        match self {
            Self::Json(value) => value,
            Self::SecretEnv(vars) => {
                let mut reply = json!({});
                reply["vars"] = Value::Array(vars.into_iter().map(|(name, value)| json!({"name":name,"value":value.as_str()})).collect());
                reply
            }
        }
    }
}

pub fn script(command: &str, vars: &[(String, Zeroizing<String>)]) -> String {
    let mut script = String::with_capacity(
        command.len()
            + vars
                .iter()
                .map(|(name, value)| name.len() + value.len() + 11 + 3 * value.matches('\'').count())
                .sum::<usize>(),
    );
    for (name, value) in vars {
        script.push_str("export ");
        script.push_str(name);
        script.push_str("='");
        script.push_str(&Zeroizing::new(value.replace('\'', r"'\''")));
        script.push_str("'\n");
    }
    script.push_str(command);
    script
}

pub fn windows_script(command: &str, vars: &[(String, Zeroizing<String>)]) -> Zeroizing<String> {
    let values: Vec<_> = vars.iter().map(|(name, value)| (name, ps_quote(value))).collect();
    let size = values.iter().map(|(name, value)| name.len() + value.len() + 7).sum::<usize>();
    let mut script = Zeroizing::new(String::with_capacity(command.len() + size));
    for (name, value) in values {
        script.push_str("$env:");
        script.push_str(name);
        script.push('=');
        script.push_str(&value);
        script.push('\n');
    }
    script.push_str(command);
    script
}

/// The values that are worth hiding, the longest one first.
pub fn maskable(vars: &[(String, Zeroizing<String>)]) -> Vec<&str> {
    let mut values: Vec<_> = vars.iter().map(|(_, v)| v.as_str()).filter(|v| v.len() >= 4).collect();
    values.sort_unstable_by_key(|v| std::cmp::Reverse(v.len()));
    values
}

pub fn exec_error(fault: ManagerError, started: bool) -> ErrorCode {
    match fault {
        ManagerError::Channel(ChannelError::Closed | ChannelError::TransportLost) if started => RemoteStateUnknown,
        _ => manager_error(fault),
    }
}

fn mask(bytes: &mut Vec<u8>, values: &[&str]) {
    if bytes.is_empty() {
        return;
    }
    let mut text = Zeroizing::new(String::from_utf8_lossy(bytes).into_owned());
    for value in values {
        if text.contains(value) {
            text = Zeroizing::new(text.replace(value, "***"));
        }
    }
    bytes.zeroize();
    *bytes = std::mem::take(&mut *text).into_bytes();
}

pub fn prepare_put(args: &mut Value) -> Result<Vec<u8>, ErrorCode> {
    let original = args.take();
    let encoding = original["encoding"].as_str();
    *args = json!({"path":original["path"].as_str(),"encoding":encoding});
    let content = original["content"].as_str().ok_or(InvalidArguments)?;
    let bytes = match encoding {
        Some("text") if content.len() <= FILE_BYTES => content.as_bytes().to_owned(),
        Some("base64") if content.len() <= FILE_BYTES.div_ceil(3) * 4 => STANDARD.decode(content).map_err(|_| InvalidArguments)?,
        Some("text" | "base64") => return Err(TooLarge),
        _ => return Err(InvalidArguments),
    };
    if bytes.len() > FILE_BYTES {
        return Err(TooLarge);
    }
    args["bytes"] = json!(bytes.len());
    args["sha256"] = json!(hex::encode(Sha256::digest(&bytes)));
    Ok(bytes)
}

pub async fn execute(
    manager: &Arc<ConnectionManager>,
    target: Target,
    tool: ToolName,
    args: &Value,
    upload: Result<Vec<u8>, ErrorCode>,
    vars: Vec<(String, Zeroizing<String>)>,
    started: &mut bool,
) -> Result<Output, ErrorCode> {
    let (id, route) = match target {
        Target::Local(value) => return Ok(Output::Json(value)),
        Target::SecretEnv => return Ok(Output::SecretEnv(vars)),
        Target::Job(job) => {
            *started = args["stop"] == true;
            return Ok(Output::Json(job.read(args).await));
        }
        Target::Remote(id, route) => (id, route),
    };
    let text = |name: &str| args[name].as_str().ok_or(InvalidArguments);
    let lines = || args["lines"].as_u64().map(|n| n as u32).ok_or(InvalidArguments);
    match tool {
        Hosts | Secrets | SecretEnv | Job | Upload | Download | Windows | Screenshot | Elements | Wait | Click | Type | Key | Scroll | Drag | Hover
        | Window | Clipboard | Notify | Desktop => Err(Internal),
        Stats => {
            let (sample, disks) = manager.sample_once(id, &route).await.map_err(|e| match e {
                CollectError::Manager(e) => manager_error(e),
                CollectError::Sftp(e) => sftp_error(e),
                CollectError::Paused => Busy,
                CollectError::Unsupported | CollectError::Unavailable => RemoteError,
            })?;
            let memory = sample
                .memory
                .map(|m| json!({"total":m.total,"available":m.available,"swap_total":m.swap_total,"swap_free":m.swap_free}));
            let network = sample.net.map(|items| {
                items
                    .iter()
                    .map(|i| json!({"name":i.name,"received":i.received,"sent":i.sent}))
                    .collect::<Vec<_>>()
            });
            let io = sample.io.map(|items| {
                items
                    .iter()
                    .map(|d| json!({"name":d.name,"read":d.read,"written":d.written}))
                    .collect::<Vec<_>>()
            });
            let cores = sample.cores.map(|items| items.iter().map(|(_, share)| *share).collect::<Vec<_>>());
            let disks = disks.map(|items| {
                items
                    .iter()
                    .map(|d| json!({"path":d.path,"total":d.total,"used":d.used,"available":d.available}))
                    .collect::<Vec<_>>()
            });
            Ok(json!({"cpu":sample.cpu,"cores":cores,"memory":memory,"disks":disks,"io":io,"network":network,"load":sample.load,"uptime":sample.uptime}))
        }
        Ls | Cat | Put => {
            let bytes = upload?;
            let path = text("path")?;
            let (sftp, _, windows) = manager.sftp_routed(id, Some(&route), Unattended).await.map_err(manager_error)?;
            let path = &absolute(&sftp, path, windows).await?;
            if tool == Cat {
                return cat(&sftp, path).await.map(Output::Json);
            }
            if tool == Put {
                return put(sftp, path, windows, &mut &bytes[..], started).await.map(Output::Json);
            }
            let entries = sftp.list(path, ENTRIES).await.map_err(sftp_error)?;
            Ok(Value::Array(
                entries
                    .into_iter()
                    .map(|e| {
                        let kind = match e.meta.kind {
                            Kind::File => "file",
                            Kind::Dir => "dir",
                            Kind::Symlink => "symlink",
                            Kind::Other => "other",
                        };
                        json!({"name":e.name,"addressable":e.addressable,"kind":kind,"size":e.meta.size,"mtime":e.meta.modified,"mode":e.meta.mode})
                    })
                    .collect(),
            ))
        }
        Services => {
            let services = manager.services(id, Unattended).await.map_err(manager_error)?;
            Ok(Value::Array(
                services
                    .into_iter()
                    .map(|s| json!({"unit":s.unit,"load":s.load,"active":s.active,"sub":s.sub,"description":s.description}))
                    .collect(),
            ))
        }
        Containers => {
            let containers = manager.docker(id, Unattended).ps().await.map_err(docker_error)?;
            Ok(Value::Array(
                containers
                    .into_iter()
                    .map(|c| json!({"id":c.id,"name":c.name,"image":c.image,"state":c.state,"status":c.status,"project":c.project}))
                    .collect(),
            ))
        }
        ServiceLogs | ContainerLogs => {
            let (text, truncated) = if tool == ServiceLogs {
                manager.journal(id, Unattended, text("unit")?, lines()?).await.map_err(manager_error)?
            } else {
                manager
                    .docker(id, Unattended)
                    .logs_tail(text("container")?, lines()?)
                    .await
                    .map_err(docker_error)?
            };
            Ok(json!({"text":text,"truncated":truncated}))
        }
        Exec => {
            let command = text("command")?;
            let spec = ExecSpec {
                connection: id,
                route,
                mode: Unattended,
                script: script(command, &vars),
                stdin_tail: None,
                timeout: Some(Duration::from_secs(args["timeout_secs"].as_u64().ok_or(InvalidArguments)?)),
                stdout_limit: STREAM_BYTES,
                stderr_limit: STREAM_BYTES,
                follow: false,
                stopped: manager.lock_changes(),
            };
            let values = maskable(&vars);
            let filter = |bytes: &mut Vec<u8>| mask(bytes, &values);
            let out = manager
                .exec_native(
                    spec,
                    windows_script(command, &vars),
                    started,
                    if values.is_empty() { None } else { Some(&filter) },
                )
                .await
                .map_err(|e| exec_error(e, *started))?;
            let exit = match out.end {
                CommandEnd::Exited(exit) => exit,
                CommandEnd::TimedOut | CommandEnd::Stopped if *started => return Err(RemoteStateUnknown),
                CommandEnd::TimedOut => return Err(Timeout),
                CommandEnd::Stopped => return Err(Cancelled),
            };
            let (stdout, stdout_truncated) = stream(&out.stdout, out.stdout_truncated);
            let (stderr, stderr_truncated) = stream(&out.stderr, out.stderr_truncated);
            Ok(json!({"exit_code":exit,"stdout":stdout,"stderr":stderr,"stdout_truncated":stdout_truncated,"stderr_truncated":stderr_truncated}))
        }
    }
    .map(Output::Json)
}

fn stream(bytes: &[u8], truncated: bool) -> (String, bool) {
    let mut text = log_text(bytes, truncated);
    let truncated = truncated || text.len() > STREAM_BYTES;
    text.truncate(text.floor_char_boundary(STREAM_BYTES));
    (text, truncated)
}

async fn cat(sftp: &Sftp, path: &str) -> Result<Value, ErrorCode> {
    let (file, _) = sftp.open_file(path).await.map_err(sftp_error)?.ok_or(RemoteError)?;
    let read = file.read_prefix(FILE_BYTES).await;
    let close = sftp.close(file).await;
    let (mut bytes, truncated) = read.map_err(sftp_error)?;
    close.map_err(sftp_error)?;
    if truncated
        && let Err(err) = std::str::from_utf8(&bytes)
        && err.error_len().is_none()
        && !bytes.contains(&0)
    {
        bytes.truncate(err.valid_up_to());
    }
    if let Ok(text) = std::str::from_utf8(&bytes)
        && !bytes.contains(&0)
        && fits_text_reply(text, truncated)
    {
        return Ok(json!({"content":text,"encoding":"text","truncated":truncated}));
    }
    Ok(json!({"content":STANDARD.encode(bytes),"encoding":"base64","truncated":truncated}))
}

fn fits_text_reply(text: &str, truncated: bool) -> bool {
    let empty = rokan_tools_proto::Reply::Ok(json!({"content":"","encoding":"text","truncated":truncated}));
    let mut len = serde_json::to_vec(&empty).map_or(crate::MAX_REQUEST, |v| v.len());
    for byte in text.bytes() {
        len += match byte {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' | 8 | 12 => 2,
            0..=31 => 6,
            _ => 1,
        };
        if len > crate::MAX_REQUEST {
            return false;
        }
    }
    true
}

struct Temporary {
    sftp: Arc<Sftp>,
    path: String,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.path.is_empty() {
            let sftp = self.sftp.clone();
            let path = std::mem::take(&mut self.path);
            tokio::spawn(async move {
                let _ = sftp.remove(&path).await;
            });
        }
    }
}

pub async fn absolute(sftp: &Sftp, path: &str, windows: bool) -> Result<String, ErrorCode> {
    let path = if windows {
        windows_path(path).ok_or(InvalidArguments)?
    } else {
        path.to_owned()
    };
    if path.starts_with('/') {
        return Ok(path);
    }
    let home = sftp.realpath(".").await.map_err(sftp_error)?;
    Ok(format!("{}/{path}", home.trim_end_matches('/')))
}

pub async fn put(sftp: Arc<Sftp>, path: &str, windows: bool, content: &mut (impl AsyncRead + Unpin), started: &mut bool) -> Result<Value, ErrorCode> {
    if windows && !windows_writable(path) {
        return Err(InvalidArguments);
    }
    let (parent, name) = split_remote(path).ok_or(InvalidArguments)?;
    let (path, existing) = destination(&sftp, parent, name).await.map_err(sftp_error)?;
    if existing.as_ref().is_some_and(|found| found.kind != Kind::File) {
        return Err(RemoteError);
    }
    let replaced = existing.filter(|_| !windows);
    let private = windows || replaced.is_some();
    let mode = if windows {
        0o600
    } else {
        replaced.as_ref().and_then(|found| found.mode).unwrap_or(0o644) & 0o777
    };
    let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
    let temp = format!("{dir}.rokan-{}", random_uuid().map_err(|_| Internal)?);
    let file = sftp.create(&temp, if private { 0o600 } else { 0o644 }).await.map_err(sftp_error)?;
    let mut tmp = Temporary {
        sftp: sftp.clone(),
        path: temp,
    };
    let write = async {
        let size = sftp.upload(&file, 0, content, &AtomicU64::new(0)).await.map_err(copy_error)?;
        settle(&sftp, &file, replaced.as_ref(), false, mode).await.map_err(sftp_error)?;
        Ok(size)
    }
    .await;
    let close = sftp.close(file).await;
    let result = async {
        let size = write?;
        close.map_err(sftp_error)?;
        *started = true;
        if sftp.supports(Extension::PosixRename) {
            sftp.rename_over(&tmp.path, &path).await
        } else {
            sftp.rename(&tmp.path, &path).await
        }
        .map_err(|e| match e {
            SftpError::Closed | SftpError::Timeout => RemoteStateUnknown,
            e => sftp_error(e),
        })?;
        Ok(json!({"bytes":size}))
    }
    .await;
    if result.is_err() {
        let _ = sftp.remove(&tmp.path).await;
    }
    tmp.path.clear();
    result
}

pub fn output_bytes(tool: ToolName, value: &Value) -> u64 {
    let len = |key: &str| value[key].as_str().map_or(0, str::len);
    let size = match tool {
        Exec => len("stdout") + len("stderr"),
        Job if value.is_object() => len("output"),
        Cat if value["encoding"] == "base64" => value["content"].as_str().map_or(0, |s| s.trim_end_matches('=').len() * 3 / 4),
        Cat => len("content"),
        ServiceLogs | ContainerLogs => len("text"),
        Put | Upload => 0,
        Screenshot | Clipboard if let Some(size) = desktop::picture_bytes(value) => size,
        _ => value.to_string().len(),
    };
    size as u64
}

pub fn copy_error(e: CopyError) -> ErrorCode {
    match e {
        CopyError::Remote(e) => sftp_error(e),
        CopyError::Local(_) => Cancelled,
        CopyError::Short => RemoteError,
    }
}

pub fn sftp_error(e: SftpError) -> ErrorCode {
    match e {
        SftpError::TooMany => TooLarge,
        SftpError::Timeout => Timeout,
        _ => RemoteError,
    }
}

fn docker_error(e: DockerError) -> ErrorCode {
    match e {
        DockerError::Manager(e) => manager_error(e),
        _ => RemoteError,
    }
}

pub fn manager_error(e: ManagerError) -> ErrorCode {
    if e.is_unsupported() {
        return Unsupported;
    }
    if e.needs_agent() {
        return NeedsAgent;
    }
    let cause = match e {
        ManagerError::Connect(e) => e,
        ManagerError::Login(e) => e.cause,
        ManagerError::HostKey { .. } | ManagerError::HostKeyUnexpected { .. } => return HostKeyUntrusted,
        ManagerError::Locked => return Locked,
        ManagerError::Channel(ChannelError::Timeout) | ManagerError::CommandLimit(CommandLimit::Deadline) => return Timeout,
        ManagerError::CommandLimit(CommandLimit::Output) => return TooLarge,
        ManagerError::Profile(ConnectionError::Incomplete { .. }) => return NeedsInteractiveLogin,
        ManagerError::Profile(ConnectionError::RouteChanged) => return Denied,
        ManagerError::Channel(ChannelError::Rejected(ref reason)) if reason == "invalid service unit" => return InvalidArguments,
        _ => return RemoteError,
    };
    match cause {
        ConnectError::Timeout { .. } => Timeout,
        ConnectError::HostKeyRejected { .. } => HostKeyUntrusted,
        ConnectError::Auth { error, .. } => match error {
            AuthError::Locked => Locked,
            AuthError::Cancelled => Cancelled,
            AuthError::InteractionRequired | AuthError::Exhausted { .. } => NeedsInteractiveLogin,
            _ => RemoteError,
        },
        _ => RemoteError,
    }
}
