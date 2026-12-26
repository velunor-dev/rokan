//! Probe existing sockets before removal. Check type, device and inode before
//! unlinking so shutdown cannot remove a replacement.

use super::reply;
use crate::{ServerHandle, Tools};
use std::fs::{self, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::{UnixListener, UnixStream};
use tokio::task::JoinSet;

fn unlink(path: &Path, original: &Metadata) -> io::Result<()> {
    let current = fs::symlink_metadata(path)?;
    if !current.file_type().is_socket() || (current.dev(), current.ino()) != (original.dev(), original.ino()) {
        return Err(ErrorKind::AddrInUse.into());
    }
    fs::remove_file(path)
}

async fn bind(path: &Path) -> io::Result<UnixListener> {
    match fs::symlink_metadata(path) {
        Ok(original) if original.file_type().is_socket() => match UnixStream::connect(path).await {
            Ok(_) => return Err(ErrorKind::AddrInUse.into()),
            Err(err) if err.kind() == ErrorKind::ConnectionRefused => unlink(path, &original)?,
            Err(err) => return Err(err),
        },
        Ok(_) => return Err(ErrorKind::AddrInUse.into()),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    UnixListener::bind(path)
}

pub async fn serve_socket(tools: Arc<Tools>, path: PathBuf) -> io::Result<ServerHandle> {
    let listener = bind(&path)
        .await
        .inspect_err(|e| log::error!(target: "tools", "cli bind failed reason={:?}", e.kind()))?;
    let original = fs::symlink_metadata(&path)?;
    if let Err(err) = fs::set_permissions(&path, Permissions::from_mode(0o600)) {
        let _ = unlink(&path, &original);
        return Err(err);
    }
    let task = tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                _ = clients.join_next(), if !clients.is_empty() => {}
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) if clients.len() < 16 => {
                        clients.spawn(reply(tools.clone(), stream));
                    }
                    Ok(_) => {}
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        }
    });
    log::info!(target: "tools", "cli started");
    Ok(ServerHandle {
        addr: None,
        path: Some(path.clone()),
        shutdown: Mutex::new(Some(Box::new(move || {
            log::info!(target: "tools", "cli stopping");
            task.abort();
            let _ = unlink(&path, &original);
        }))),
    })
}
