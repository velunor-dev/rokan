//! One bounded newline-delimited request per connection.
//! shortcut: wiping the reply leaves copies in allocations released as serde grows its buffer,
//! use a wiping writer if the threat model includes residual process memory.
//! Keep the client write side open until the reply: EOF cancels the active call.
//! Drain any extra input without dispatching a second request. A file transfer keeps the connection
//! for its content. Refuse one whose content came with the request: the line's buffer has taken the
//! start of it. The client reads the reply even when the transfer fails. The reply to a complete
//! transfer has no deadline: a pager may still hold the last of the content.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::serve_socket;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::serve_socket;

use std::io;
use std::sync::Arc;
use std::time::Duration;

use rokan_tools_proto::{
    ErrorCode, Reply, Request,
    ToolName::{Download, Upload},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Mutex;
use tokio::time::timeout;
use zeroize::{Zeroize, Zeroizing};

use crate::service::Caller;
use crate::stream::{Connection, Stream};
use crate::{MAX_REQUEST, Tools, error};

async fn reply(tools: Arc<Tools>, mut stream: impl Connection + 'static) -> io::Result<()> {
    let mut line = Zeroizing::new(Vec::new());
    let mut reader = BufReader::new((&mut stream).take((MAX_REQUEST + 1) as u64));
    timeout(Duration::from_secs(10), reader.read_until(b'\n', &mut line)).await??;
    if line.pop() != Some(b'\n') {
        return Ok(());
    }
    let early = !reader.buffer().is_empty();
    let reply = match serde_json::from_slice::<Request>(&line) {
        Ok(request) => {
            let key = Zeroizing::new(request.key);
            drop(line);
            let transfer = matches!(request.tool, Upload | Download);
            if transfer && early {
                Reply::Error(error(ErrorCode::InvalidArguments))
            } else if transfer {
                let stream = Arc::new(Mutex::new(Stream::new(stream)));
                let result = tools.call_from(&key, request.tool, request.args, Caller::Transfer(stream.clone())).await;
                let complete = result.is_ok();
                let mut line = serde_json::to_vec(&result.map_or_else(Reply::Error, Reply::Ok))?;
                line.push(b'\n');
                let mut stream = stream.lock().await;
                let finish = stream.finish(&line);
                return if complete {
                    finish.await
                } else {
                    timeout(Duration::from_secs(10), finish).await?
                };
            } else {
                let mut sink = tokio::io::sink();
                tokio::select! {
                    _ = tokio::io::copy(&mut stream, &mut sink) => return Ok(()),
                    result = tools.call(&key, request.tool, request.args) => match result {
                        Ok(value) => Reply::Ok(value),
                        Err(err) => Reply::Error(err),
                    }
                }
            }
        }
        Err(_) => Reply::Error(error(ErrorCode::InvalidArguments)),
    };
    let encoded = serde_json::to_vec(&reply);
    if let Reply::Ok(mut value) = reply
        && let Some(vars) = value.get_mut("vars").and_then(|v| v.as_array_mut())
    {
        for var in vars {
            if let serde_json::Value::String(value) = &mut var["value"] {
                value.zeroize();
            }
        }
    }
    let mut bytes = Zeroizing::new(encoded?);
    if bytes.len() > MAX_REQUEST {
        bytes = Zeroizing::new(serde_json::to_vec(&Reply::Error(error(ErrorCode::TooLarge)))?);
    }
    bytes.push(b'\n');
    timeout(Duration::from_secs(10), stream.write_all(&bytes)).await?
}

#[cfg(any(windows, test))]
fn peer_matches<T: Eq>(owner: &T, peer: io::Result<T>) -> bool {
    peer.is_ok_and(|client| &client == owner)
}

#[test]
fn pipe_peer_decision() {
    let owner = "S-1-5-21-1-2-3-1001";
    for (peer, accepted) in [
        (Ok(owner), true),
        (Ok("S-1-5-21-1-2-3-1002"), false),
        (Err(io::ErrorKind::PermissionDenied.into()), false),
    ] {
        assert_eq!(peer_matches(&owner, peer), accepted);
    }
}
