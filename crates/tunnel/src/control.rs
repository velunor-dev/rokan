//! The control socket: one line in, one line out, then the end. `status` answers the status as JSON. `reload` applies
//! the files as they are now and answers the same, or `error: <reason>` when it changed nothing. Only the owner (this
//! process) and root can connect.
//! `ask` is the agent's side of it. The agent is root and this process faces the internet, so it takes no more than a
//! bounded answer within a bounded time. macOS refuses a new time-out once the other side has closed; the answer is
//! still there to read.
//! SIGTERM ends the process after telling every peer.

use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use socket2::{Domain, SockAddr, Socket, Type};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};

use crate::{Node, log, within};

const REQUEST: u64 = 64;
const REPLY: usize = 1 << 20;
const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) async fn serve(node: &Arc<Node>, socket: &Path) -> io::Result<()> {
    let mut term = signal(SignalKind::terminate())?;
    if let Err(error) = fs::remove_file(socket)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(error);
    }
    let listener = UnixListener::bind(socket)?;
    fs::set_permissions(socket, Permissions::from_mode(0o600))?;
    loop {
        tokio::select! {
            _ = term.recv() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let node = node.clone();
                    tokio::spawn(async move { answer(&node, stream).await });
                }
                Err(error) => {
                    log(format_args!("control: {error}"));
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }
    log(format_args!("stopping"));
    node.close().await;
    Ok(())
}

/// Sends one request to the process behind `socket`, whose status can be read as any type that knows a part of it. A
/// refusal is `Other`, which no failure is.
pub fn ask<T: DeserializeOwned>(socket: &Path, request: &str, limit: Duration) -> io::Result<T> {
    let deadline = Instant::now() + limit;
    let mut stream = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    stream.connect_timeout(&SockAddr::unix(socket)?, limit)?;
    stream.set_write_timeout(Some(limit))?;
    stream.write_all(format!("{request}\n").as_bytes())?;
    let mut reply = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero());
        if let Err(error) = stream.set_read_timeout(Some(left.ok_or(io::ErrorKind::TimedOut)?))
            && error.kind() != io::ErrorKind::InvalidInput
        {
            return Err(error);
        }
        match stream.read(&mut chunk)? {
            0 => break,
            read => reply.extend_from_slice(&chunk[..read]),
        }
        if reply.len() > REPLY {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
    }
    match reply.strip_prefix(b"error: ") {
        Some(reason) => Err(io::Error::other(String::from_utf8_lossy(reason).trim_end().to_owned())),
        None => Ok(serde_json::from_slice(&reply)?),
    }
}

async fn answer(node: &Node, mut stream: UnixStream) -> io::Result<()> {
    let (reader, mut writer) = stream.split();
    let mut line = String::new();
    within(PATIENCE, BufReader::new(reader.take(REQUEST)).read_line(&mut line)).await?;
    let result = match line.as_str() {
        "status\n" => Ok(()),
        "reload\n" => node.reload().await,
        _ => Err(io::Error::other("unknown request")),
    };
    let mut reply = match result {
        Ok(()) => serde_json::to_string(&node.status())?,
        Err(error) => format!("error: {error}"),
    };
    reply.push('\n');
    within(PATIENCE, writer.write_all(reply.as_bytes())).await
}
