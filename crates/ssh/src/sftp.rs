//! Typed SFTP operations and pipelined transfers over StreamChannel. Require the advertised
//! extension version before use. Reject NUL paths. Build paths only from addressable listing
//! names (single UTF-8 components). SFTPv3 longname owner guesses are for display only.
//! Keep creation exclusive even for symlinks. Reapply private permissions after MKDIR because
//! a server may mask or ignore them. No readback verifies the mode.
//!
//! Keep opens in independent tasks so cancellation cannot strand a late handle. Dropping a live
//! handle schedules CLOSE, while abandon leaves cleanup to session teardown. Preserve a read or
//! listing error over a close error. Neither a short read nor a reported size of zero (e.g.
//! /proc) proves EOF.
//!
//! A listing sends READDIRS requests at a time, so an ordinary directory takes two round trips. OpenSSH answers
//! up to 100 names to each, and a larger batch would mostly fetch end-of-file replies. Topping up the batch as
//! replies arrive would cost a small directory a third round trip. Read a whole batch, since a reply after the
//! end can still hold names, but ignore error statuses after the end. The names are complete without the reply
//! to CLOSE, so only send it, but before returning: a Windows server may refuse to remove a directory that
//! is still open.
//!
//! Opening a FIFO without a writer blocks the server, and with it everyone who shares the session.
//! open_file looks at the path first. A file replaced between the two still blocks.
//!
//! Share permits across transfers until local write or remote acknowledgement, including
//! short-read refills. Drain replies while waiting for permits or input to avoid starving other
//! copies. Results are ordered, so later requests can be in flight when an error surfaces.
//! Retire the session and close its budget on timeout or connection failure.
//!
//! shortcut: a reply timeout only marks the session dead and queues `close_session`; when the
//! library's write task is stuck on a server that no longer reads, the channel stays open until
//! the connection ends. Upgrade by closing the channel directly if that shows up in practice.

use std::collections::HashMap;
use std::ops::Range;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures_util::future::join_all;
use futures_util::stream::FuturesOrdered;
use futures_util::{FutureExt, StreamExt};
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error;
use russh_sftp::extensions::{FSYNC, POSIX_RENAME, STATVFS};
use russh_sftp::protocol::{File, FileAttributes, FileType, OpenFlags, Packet, SftpHandle, SftpString, StatusCode};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::runtime;
use tokio::sync::{Semaphore, SemaphorePermit, watch};

use crate::channel::CloseReason;
use crate::stream::StreamChannel;

pub const BLOCK: usize = 32 * 1024;
pub const REQUESTS: usize = 64;
const READDIRS: usize = 4;
const LSETSTAT: &str = "lsetstat@openssh.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SftpError {
    NotFound,
    PermissionDenied,
    Unsupported,
    Failure(String),
    Protocol(String),
    TooMany,
    Timeout,
    Closed,
}

#[derive(Debug)]
pub enum CopyError {
    Remote(SftpError),
    Local(std::io::Error),
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extension {
    PosixRename,
    Fsync,
    Lsetstat,
    Statvfs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Statvfs {
    pub fragment: u64,
    pub blocks: u64,
    pub free: u64,
    pub available: u64,
    pub id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub kind: Kind,
    pub size: Option<u64>,
    pub modified: Option<u64>,
    pub mode: Option<u32>,
    pub ids: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub addressable: bool,
    pub meta: Metadata,
    pub owner: Option<String>,
}

pub struct Sftp {
    raw: RawSftpSession,
    me: Weak<Sftp>,
    dead: AtomicBool,
    ended: watch::Receiver<Option<CloseReason>>,
    extensions: HashMap<String, String>,
    runtime: runtime::Handle,
    budget: Semaphore,
}

pub struct Handle {
    sftp: Arc<Sftp>,
    id: SftpHandle,
    closed: bool,
}

impl Handle {
    pub async fn read_to_eof(&self, limit: usize) -> Result<Vec<u8>, SftpError> {
        match self.read_prefix(limit).await? {
            (_, true) => Err(SftpError::TooMany),
            (data, false) => Ok(data),
        }
    }

    pub async fn read_prefix(&self, limit: usize) -> Result<(Vec<u8>, bool), SftpError> {
        let sftp = &self.sftp;
        let mut data = Vec::new();
        loop {
            if sftp.is_closed() {
                return Err(SftpError::Closed);
            }
            let chunk = match sftp.raw.read(&self.id, data.len() as u64, BLOCK as u32).await {
                Err(Error::Status(status)) if status.status_code == StatusCode::Eof => return Ok((data, false)),
                chunk => chunk.map_err(|error| sftp.fail(error))?.data,
            };
            if chunk.is_empty() || chunk.len() > BLOCK {
                return Err(SftpError::Protocol("read answered no data or more than requested".to_owned()));
            }
            if data.len() + chunk.len() > limit {
                data.extend_from_slice(&chunk[..limit - data.len()]);
                return Ok((data, true));
            }
            data.extend_from_slice(&chunk);
        }
    }

    pub fn abandon(mut self) {
        self.closed = true;
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.closed || self.sftp.is_closed() {
            return;
        }
        let (sftp, id) = (self.sftp.clone(), std::mem::take(&mut self.id));
        self.sftp.runtime.spawn(async move {
            let _ = sftp.call(sftp.raw.close(id)).await;
        });
    }
}

fn checked(path: &str) -> Result<&str, SftpError> {
    match path.contains('\0') {
        true => Err(SftpError::Protocol("path contains NUL".to_owned())),
        false => Ok(path),
    }
}

fn classify(error: Error) -> SftpError {
    match error {
        Error::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => SftpError::NotFound,
            StatusCode::PermissionDenied => SftpError::PermissionDenied,
            StatusCode::OpUnsupported => SftpError::Unsupported,
            _ => SftpError::Failure(status.error_message),
        },
        Error::Timeout => SftpError::Timeout,
        Error::IO(_) => SftpError::Closed,
        Error::UnexpectedBehavior(text) if text == "session closed" || text == "sender dropped" || text.starts_with("SendError") => SftpError::Closed,
        other => SftpError::Protocol(other.to_string()),
    }
}

fn metadata(attrs: &FileAttributes) -> Metadata {
    let kind = match attrs.file_type() {
        FileType::File => Kind::File,
        FileType::Dir => Kind::Dir,
        FileType::Symlink => Kind::Symlink,
        FileType::Other => Kind::Other,
    };
    Metadata {
        kind,
        size: attrs.size,
        modified: attrs.mtime.map(u64::from),
        mode: attrs.permissions.map(|mode| mode & 0o7777),
        ids: attrs.uid.zip(attrs.gid),
    }
}

fn entry(file: &File) -> Entry {
    let name = file.filename.to_str().ok().filter(|name| !name.is_empty() && !name.contains(['/', '\0']));
    Entry {
        name: name.map_or_else(|| file.filename.to_string_lossy().into_owned(), str::to_owned),
        addressable: name.is_some(),
        meta: metadata(&file.attrs),
        owner: owner(file),
    }
}

fn owner(file: &File) -> Option<String> {
    let fields: Vec<&str> = file.longname.split_whitespace().take(9).collect();
    match fields[..] {
        [_, _, owner, ..] if fields.len() == 9 => Some(owner.to_owned()),
        _ => file.attrs.uid.map(|uid| uid.to_string()),
    }
}

fn mode(mode: u32) -> FileAttributes {
    FileAttributes {
        permissions: Some(mode),
        ..FileAttributes::empty()
    }
}

impl Sftp {
    pub async fn open(stream: StreamChannel, reply_timeout: Duration) -> Result<Arc<Sftp>, SftpError> {
        let ended = stream.closed();
        let config = russh_sftp::client::Config {
            request_timeout_secs: reply_timeout.as_secs(),
            ..russh_sftp::client::Config::default()
        };
        let raw = RawSftpSession::new_with_config(stream, config);
        let version = raw.init().await.map_err(classify)?;
        Ok(Arc::new_cyclic(|me| Sftp {
            raw,
            me: me.clone(),
            dead: AtomicBool::new(false),
            ended,
            extensions: version.extensions,
            runtime: runtime::Handle::current(),
            budget: Semaphore::new(REQUESTS),
        }))
    }

    pub fn is_closed(&self) -> bool {
        self.dead.load(Ordering::SeqCst) || self.ended.borrow().is_some()
    }

    pub fn supports(&self, extension: Extension) -> bool {
        let (name, wanted) = match extension {
            Extension::PosixRename => (POSIX_RENAME, "1"),
            Extension::Fsync => (FSYNC, "1"),
            Extension::Lsetstat => (LSETSTAT, "1"),
            Extension::Statvfs => (STATVFS, "2"),
        };
        self.extensions.get(name).is_some_and(|version| version == wanted)
    }

    fn fail(&self, error: Error) -> SftpError {
        let error = classify(error);
        if matches!(error, SftpError::Timeout | SftpError::Closed) && !self.dead.swap(true, Ordering::SeqCst) {
            let _ = self.raw.close_session();
            self.budget.close();
        }
        error
    }

    async fn call<T>(&self, request: impl Future<Output = Result<T, Error>>) -> Result<T, SftpError> {
        if self.is_closed() {
            return Err(SftpError::Closed);
        }
        request.await.map_err(|error| self.fail(error))
    }

    async fn handle(&self, path: &str, open: Option<(OpenFlags, FileAttributes)>) -> Result<Handle, SftpError> {
        let path = checked(path)?.to_owned();
        let Some(sftp) = self.me.upgrade() else {
            return Err(SftpError::Closed);
        };
        let task = self.runtime.spawn(async move {
            let opened = match open {
                Some((flags, attrs)) => sftp.call(sftp.raw.open(path, flags, attrs)).await,
                None => sftp.call(sftp.raw.opendir(path)).await,
            };
            opened.map(|opened| Handle {
                sftp,
                id: opened.handle,
                closed: false,
            })
        });
        task.await.unwrap_or(Err(SftpError::Closed))
    }

    pub async fn realpath(&self, path: &str) -> Result<String, SftpError> {
        let name = self.call(self.raw.realpath(checked(path)?)).await?;
        let Some(file) = name.files.into_iter().next() else {
            return Err(SftpError::Protocol("realpath answered no name".to_owned()));
        };
        file.filename
            .into_string()
            .map_err(|_| SftpError::Protocol("realpath answered a name that is not UTF-8".to_owned()))
    }

    pub async fn list(&self, dir: &str, limit: usize) -> Result<Vec<Entry>, SftpError> {
        let handle = self.handle(dir, None).await?;
        let (mut entries, mut ended) = (Vec::new(), false);
        while !ended {
            if self.is_closed() {
                return Err(SftpError::Closed);
            }
            for reply in join_all((0..READDIRS).map(|_| self.raw.readdir(&handle.id))).await {
                let name = match reply {
                    Err(Error::Status(status)) if ended || status.status_code == StatusCode::Eof => {
                        ended = true;
                        continue;
                    }
                    name => name.map_err(|error| self.fail(error))?,
                };
                let named = name.files.iter().filter(|file| !matches!(file.filename.as_bytes(), b"." | b".."));
                entries.extend(named.map(entry));
            }
            if entries.len() > limit {
                return Err(SftpError::TooMany);
            }
        }
        let _ = self.close(handle).now_or_never();
        Ok(entries)
    }

    pub async fn read_all(&self, path: &str, limit: usize) -> Result<Vec<u8>, SftpError> {
        let handle = self.open_read(path).await?;
        let read = handle.read_to_eof(limit).await;
        let closed = self.close(handle).await;
        read.and_then(|data| closed.map(|()| data))
    }

    pub async fn statvfs(&self, path: &str) -> Result<Statvfs, SftpError> {
        if !self.supports(Extension::Statvfs) {
            return Err(SftpError::Unsupported);
        }
        let reply = self.call(self.raw.statvfs(checked(path)?)).await?;
        Ok(Statvfs {
            fragment: reply.fragment_size,
            blocks: reply.blocks,
            free: reply.blocks_free,
            available: reply.blocks_avail,
            id: reply.fs_id,
        })
    }

    pub async fn stat(&self, path: &str) -> Result<Metadata, SftpError> {
        Ok(metadata(&self.call(self.raw.stat(checked(path)?)).await?.attrs))
    }

    pub async fn lstat(&self, path: &str) -> Result<Metadata, SftpError> {
        Ok(metadata(&self.call(self.raw.lstat(checked(path)?)).await?.attrs))
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), SftpError> {
        self.call(self.raw.mkdir(checked(path)?, FileAttributes::empty())).await.map(drop)
    }

    pub async fn mkdir_with_mode(&self, path: &str, permissions: u32) -> Result<(), SftpError> {
        self.call(self.raw.mkdir(checked(path)?, mode(permissions))).await.map(drop)
    }

    pub async fn mkdir_private(&self, path: &str) -> Result<(), SftpError> {
        self.mkdir_with_mode(path, 0o700).await?;
        self.set_mode(path, 0o700).await
    }

    pub async fn rmdir(&self, path: &str) -> Result<(), SftpError> {
        self.call(self.raw.rmdir(checked(path)?)).await.map(drop)
    }

    pub async fn remove(&self, path: &str) -> Result<(), SftpError> {
        self.call(self.raw.remove(checked(path)?)).await.map(drop)
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SftpError> {
        self.call(self.raw.rename(checked(from)?, checked(to)?)).await.map(drop)
    }

    pub async fn rename_over(&self, from: &str, to: &str) -> Result<(), SftpError> {
        if !self.supports(Extension::PosixRename) {
            return Err(SftpError::Unsupported);
        }
        self.call(self.raw.posix_rename(checked(from)?, checked(to)?)).await.map(drop)
    }

    pub async fn set_mode(&self, path: &str, mode: u32) -> Result<(), SftpError> {
        self.call(self.raw.setstat(checked(path)?, self::mode(mode))).await.map(drop)
    }

    pub async fn lset_mode(&self, path: &str, mode: u32) -> Result<(), SftpError> {
        if !self.supports(Extension::Lsetstat) {
            return Err(SftpError::Unsupported);
        }
        let request = (SftpString::from(checked(path)?.to_owned()), self::mode(mode));
        let data = russh_sftp::ser::to_bytes(&request).map_err(|error| SftpError::Protocol(error.to_string()))?;
        match self.call(self.raw.extended(LSETSTAT, data.to_vec())).await? {
            Packet::Status(status) if status.status_code == StatusCode::Ok => Ok(()),
            Packet::Status(status) => Err(classify(Error::Status(status))),
            _ => Err(SftpError::Protocol("lsetstat answered no status".to_owned())),
        }
    }

    pub async fn open_read(&self, path: &str) -> Result<Handle, SftpError> {
        self.handle(path, Some((OpenFlags::READ, FileAttributes::empty()))).await
    }

    /// None if the path is not a regular file.
    pub async fn open_file(&self, path: &str) -> Result<Option<(Handle, Metadata)>, SftpError> {
        if self.stat(path).await?.kind != Kind::File {
            return Ok(None);
        }
        let handle = self.open_read(path).await?;
        let meta = self.fstat(&handle).await?;
        Ok((meta.kind == Kind::File).then_some((handle, meta)))
    }

    pub async fn create(&self, path: &str, mode: u32) -> Result<Handle, SftpError> {
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        self.handle(path, Some((flags, self::mode(mode)))).await
    }

    pub async fn open_write(&self, path: &str) -> Result<Handle, SftpError> {
        self.handle(path, Some((OpenFlags::WRITE, FileAttributes::empty()))).await
    }

    pub async fn fstat(&self, handle: &Handle) -> Result<Metadata, SftpError> {
        Ok(metadata(&self.call(self.raw.fstat(&handle.id)).await?.attrs))
    }

    pub async fn fset_mode(&self, handle: &Handle, mode: u32) -> Result<(), SftpError> {
        self.call(self.raw.fsetstat(&handle.id, self::mode(mode))).await.map(drop)
    }

    pub async fn fset_ids(&self, handle: &Handle, (uid, gid): (u32, u32)) -> Result<(), SftpError> {
        let attrs = FileAttributes {
            uid: Some(uid),
            gid: Some(gid),
            ..FileAttributes::empty()
        };
        self.call(self.raw.fsetstat(&handle.id, attrs)).await.map(drop)
    }

    pub async fn sync(&self, handle: &Handle) -> Result<(), SftpError> {
        if !self.supports(Extension::Fsync) {
            return Err(SftpError::Unsupported);
        }
        self.call(self.raw.fsync(&handle.id)).await.map(drop)
    }

    pub async fn close(&self, mut handle: Handle) -> Result<(), SftpError> {
        handle.closed = true;
        self.call(self.raw.close(&handle.id)).await.map(drop)
    }

    async fn permit(&self) -> Result<SemaphorePermit<'_>, CopyError> {
        self.budget.acquire().await.map_err(|_| CopyError::Remote(SftpError::Closed))
    }

    async fn block(&self, handle: &Handle, mut at: u64, end: u64) -> Result<Vec<u8>, SftpError> {
        let mut block = Vec::with_capacity((end - at) as usize);
        while at < end {
            if self.is_closed() {
                return Err(SftpError::Closed);
            }
            let want = (end - at) as u32;
            let data = match self.raw.read(&handle.id, at, want).await {
                Err(Error::Status(status)) if status.status_code == StatusCode::Eof => break,
                data => data.map_err(|error| self.fail(error))?.data,
            };
            if data.is_empty() {
                break;
            }
            if data.len() > want as usize {
                return Err(SftpError::Protocol("read answered more than requested".to_owned()));
            }
            at += data.len() as u64;
            block.extend_from_slice(&data);
        }
        Ok(block)
    }

    pub async fn download(&self, handle: &Handle, range: Range<u64>, to: &mut (impl AsyncWrite + Unpin), moved: &AtomicU64) -> Result<(), CopyError> {
        let mut next = range.start;
        let mut blocks = FuturesOrdered::new();
        let mut asking = pin!(self.permit());
        loop {
            tokio::select! {
                biased;
                Some(block) = blocks.next(), if !blocks.is_empty() => {
                    let (permit, block, want): (SemaphorePermit<'_>, Vec<u8>, u64) = block?;
                    to.write_all(&block).await.map_err(CopyError::Local)?;
                    moved.fetch_add(block.len() as u64, Ordering::SeqCst);
                    drop(permit);
                    if (block.len() as u64) < want {
                        return Err(CopyError::Short);
                    }
                }
                permit = &mut asking, if next < range.end => {
                    let permit = permit?;
                    asking.set(self.permit());
                    let end = range.end.min(next + BLOCK as u64);
                    let (block, want) = (self.block(handle, next, end), end - next);
                    blocks.push_back(async move { block.await.map(|block| (permit, block, want)).map_err(CopyError::Remote) });
                    next = end;
                }
                else => return Ok(()),
            }
        }
    }

    pub async fn read_range(&self, handle: &Handle, range: Range<u64>) -> Result<Vec<u8>, SftpError> {
        let mut read = Vec::new();
        match self.download(handle, range, &mut read, &AtomicU64::new(0)).await {
            Ok(()) | Err(CopyError::Short) => Ok(read),
            Err(CopyError::Remote(error)) => Err(error),
            Err(CopyError::Local(error)) => unreachable!("{error}"),
        }
    }

    pub async fn upload(&self, handle: &Handle, offset: u64, from: &mut (impl AsyncRead + Unpin), moved: &AtomicU64) -> Result<u64, CopyError> {
        let mut next = offset;
        let mut acks = FuturesOrdered::new();
        let mut asking = pin!(self.permit());
        let (mut buffer, mut filled, mut eof) = (vec![0; BLOCK], 0, false);
        loop {
            tokio::select! {
                biased;
                Some(ack) = acks.next(), if !acks.is_empty() => {
                    let (permit, len): (SemaphorePermit<'_>, u64) = ack?;
                    moved.fetch_add(len, Ordering::SeqCst);
                    drop(permit);
                }
                read = from.read(&mut buffer[filled..]), if !eof && filled < BLOCK => {
                    match read.map_err(CopyError::Local)? {
                        0 => eof = true,
                        n => filled += n,
                    }
                }
                permit = &mut asking, if filled == BLOCK || (eof && filled > 0) => {
                    let permit = permit?;
                    asking.set(self.permit());
                    if self.is_closed() {
                        return Err(CopyError::Remote(SftpError::Closed));
                    }
                    let ack = self.raw.write_nowait(&handle.id, next, &buffer[..filled]).map_err(|error| CopyError::Remote(self.fail(error)))?;
                    let len = filled as u64;
                    acks.push_back(async move { ack.await.map(|_| (permit, len)).map_err(|error| CopyError::Remote(self.fail(error))) });
                    next += len;
                    filled = 0;
                }
                else => return Ok(next - offset),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_comes_from_the_long_name_else_the_uid() {
        let file = |longname: &str, uid| File {
            filename: "a b".into(),
            longname: longname.into(),
            attrs: FileAttributes {
                uid,
                ..FileAttributes::empty()
            },
        };
        let owner = |longname, uid| entry(&file(longname, uid)).owner;
        assert_eq!(
            owner("-rw-r--r--    1 deploy   staff  612 Nov 20 16:05 a b", Some(5)).as_deref(),
            Some("deploy")
        );
        assert_eq!(owner("drwxr-xr-x 2 0 0 4096 Jan  1  1970 a", None).as_deref(), Some("0"));
        assert_eq!(owner("a b", Some(1000)).as_deref(), Some("1000"));
        assert_eq!(owner("", None), None);
    }
}
