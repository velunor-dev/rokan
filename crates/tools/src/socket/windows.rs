//! Keep one listening instance alive while authenticating and serving each client.
//! The DACL and the process token must both identify the current user.

use super::reply;
use crate::{ServerHandle, Tools};
use rokan_winsec::{OwnerOnly, Sid, current_user, process_user};
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
use tokio::task::JoinSet;
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;

fn listen(path: &Path, sid: &Sid, first: bool) -> io::Result<NamedPipeServer> {
    let acl = OwnerOnly::new(sid, GENERIC_READ | GENERIC_WRITE)?;
    let mut attrs = acl.attributes();
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .pipe_mode(PipeMode::Byte)
            .create_with_security_attributes_raw(path, (&raw mut attrs).cast())
    }
    .map_err(|e| {
        if first && e.kind() == io::ErrorKind::PermissionDenied {
            io::ErrorKind::AddrInUse.into()
        } else {
            e
        }
    })
}

fn same_user(stream: &NamedPipeServer, sid: &Sid) -> bool {
    let mut pid = 0;
    (unsafe { GetNamedPipeClientProcessId(stream.as_raw_handle(), &mut pid) != 0 }) && super::peer_matches(sid, process_user(pid))
}

pub async fn serve_socket(tools: Arc<Tools>, path: PathBuf) -> io::Result<ServerHandle> {
    let sid = current_user()?;
    let mut listener = listen(&path, &sid, true)?;
    let name = path.clone();
    let task = tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = clients.join_next(), if !clients.is_empty() => {}
                accepted = listener.connect() => {
                    let next = loop {
                        match listen(&name, &sid, false) {
                            Ok(next) => break next,
                            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                        }
                    };
                    let stream = std::mem::replace(&mut listener, next);
                    if accepted.is_ok() && clients.len() < 16 && same_user(&stream, &sid) {
                        clients.spawn(reply(tools.clone(), stream));
                    }
                }
            }
        }
    });
    Ok(ServerHandle {
        addr: None,
        path: Some(path),
        shutdown: Mutex::new(Some(Box::new(move || task.abort()))),
    })
}
