//! SFTP test subsystem backed by local files. Map normalized /proc and /sys paths to the fixtures
//! before checking the root. As on Linux, an open file reports 0 bytes under /proc and 4096 under
//! /sys. Containment is lexical except for successful canonicalization in realpath. Symlinks may
//! escape, hence the exec_password requirement in server.rs. On Windows a drive path is
//! /C:/folder on the wire and permissions are ignored. With a mount, clients see root at that path
//! instead of its own, as a Windows server shows a folder below /C:.
//!
//! Sessions share SftpControl counters and per-operation fault queues. Only the oldest rule
//! counts requests. Log reads by original path before the byte gate, then apply queued faults
//! before fail_read. A directory read answers two names unless a batch is set. A hold blocks the next transfer once the shared threshold is reached.
//! Dropping the caller's sender does not open it. A stall blocks that session until server
//! teardown. Hang-up can simulate losing the reply after an operation took effect.
//!
//! A named pipe made by fifo gets an empty content the first time something opens it for reading. Without that,
//! code that opens one would hang its test instead of failing it.

#![cfg_attr(windows, allow(unused_mut, unused_variables))]

use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::watch;

#[derive(Debug, Clone)]
pub struct SftpConfig {
    pub root: PathBuf,
    pub posix_rename: bool,
    pub fsync: bool,
    pub lsetstat: bool,
    pub statvfs: Option<String>,
    pub proc: Option<PathBuf>,
    pub sys: Option<PathBuf>,
    pub mount: Option<PathBuf>,
}

impl SftpConfig {
    pub fn new(root: PathBuf) -> SftpConfig {
        SftpConfig {
            root,
            posix_rename: true,
            fsync: true,
            lsetstat: true,
            statvfs: None,
            proc: None,
            sys: None,
            mount: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Fault {
    Fail,
    HangUp { done: bool },
    Stall,
}

struct Hold {
    after: u64,
    open: watch::Sender<bool>,
    gate: watch::Receiver<bool>,
}

#[derive(Default)]
pub struct SftpControl {
    rules: Mutex<HashMap<String, VecDeque<(usize, Fault)>>>,
    extra: Mutex<Vec<(PathBuf, Vec<u8>)>>,
    spaces: Mutex<Vec<(PathBuf, [u64; 5])>>,
    ops: Mutex<Vec<String>>,
    reads: Mutex<Vec<(String, u64, u32)>>,
    failing: Mutex<Vec<String>>,
    short: Mutex<Option<u32>>,
    batch: Mutex<Option<usize>>,
    hold: Mutex<Option<Hold>>,
    moved: AtomicU64,
    ended: watch::Sender<bool>,
}

impl SftpControl {
    pub fn fail(&self, op: &str, nth: usize) {
        self.arm(op, nth, Fault::Fail);
    }

    pub fn hang_up(&self, op: &str, nth: usize, done: bool) {
        self.arm(op, nth, Fault::HangUp { done });
    }

    pub fn stall(&self, op: &str, nth: usize) {
        self.arm(op, nth, Fault::Stall);
    }

    pub fn extra_name(&self, dir: &str, name: &[u8]) {
        self.extra.lock().unwrap().push((PathBuf::from(dir), name.to_vec()));
    }

    pub fn space(&self, path: &str, fragment: u64, blocks: u64, free: u64, available: u64, id: u64) {
        let path = lexical(Path::new("/"), Path::new(path));
        self.spaces.lock().unwrap().push((path, [fragment, blocks, free, available, id]));
    }

    pub fn ops(&self) -> Vec<String> {
        self.ops.lock().unwrap().clone()
    }

    pub fn reads(&self) -> Vec<(String, u64, u32)> {
        self.reads.lock().unwrap().clone()
    }

    pub fn fail_read(&self, path: &str) {
        self.failing.lock().unwrap().push(path.to_owned());
    }

    pub fn short_reads(&self, max: u32) {
        *self.short.lock().unwrap() = Some(max);
    }

    pub fn batch(&self, names: usize) {
        *self.batch.lock().unwrap() = Some(names);
    }

    pub fn hold_after(&self, bytes: u64) -> watch::Sender<bool> {
        let (open, gate) = watch::channel(false);
        *self.hold.lock().unwrap() = Some(Hold {
            after: bytes,
            open: open.clone(),
            gate,
        });
        open
    }

    pub fn moved(&self) -> u64 {
        self.moved.load(Ordering::SeqCst)
    }

    pub(crate) fn release(&self) {
        self.ended.send_replace(true);
        if let Some(hold) = &*self.hold.lock().unwrap() {
            hold.open.send_replace(true);
        }
    }

    fn arm(&self, op: &str, nth: usize, fault: Fault) {
        self.rules.lock().unwrap().entry(op.to_owned()).or_default().push_back((nth, fault));
    }

    fn fault(&self, op: &str) -> Option<Fault> {
        let mut rules = self.rules.lock().unwrap();
        let queue = rules.get_mut(op)?;
        let (left, fault) = queue.front_mut()?;
        *left = left.saturating_sub(1);
        if *left > 0 {
            return None;
        }
        let fault = *fault;
        queue.pop_front();
        Some(fault)
    }

    fn failed_read(&self, path: &str) -> bool {
        let mut failing = self.failing.lock().unwrap();
        let found = failing.iter().position(|failing| failing == path);
        found.map(|at| failing.remove(at)).is_some()
    }
}

#[cfg(unix)]
pub fn fifo(path: &Path) {
    let made = std::process::Command::new("/usr/bin/mkfifo").arg(path).status().unwrap();
    assert!(made.success());
    let path = path.to_owned();
    std::thread::spawn(move || std::fs::write(path, b""));
}

/// Gives the file to another group of the user who runs the test.
#[cfg(unix)]
pub fn regroup(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt;
    let listed = std::process::Command::new("/usr/bin/id").arg("-G").output().unwrap().stdout;
    let old = std::fs::metadata(path).unwrap().gid();
    let mut groups = std::str::from_utf8(&listed).unwrap().split_whitespace().map(|id| id.parse().unwrap());
    let new = groups.find(|&id| id != old).expect("the user has only one group");
    std::os::unix::fs::chown(path, None, Some(new)).unwrap();
    new
}

fn lexical(base: &Path, path: &Path) -> PathBuf {
    let mut resolved = base.to_owned();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            other => resolved.push(other),
        }
    }
    resolved
}

pub(crate) use subsystem::serve;

mod subsystem {
    use std::collections::HashMap;
    use std::io;
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::task::{Context, Poll};

    use russh::Channel;
    use russh::server::Msg;
    use russh_sftp::extensions::{FSYNC, POSIX_RENAME, STATVFS, Statvfs};
    use russh_sftp::protocol::{
        Attrs, Data, ExtendedReply, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, SftpString, Status, StatusCode, Version,
    };
    use russh_sftp::server::{Handler, StatusReply};
    use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt, ReadBuf};

    use super::{Fault, Ordering, SftpConfig, SftpControl, lexical};

    const LSETSTAT: &str = "lsetstat@openssh.com";

    pub(crate) async fn serve(channel: Channel<Msg>, config: SftpConfig, control: Arc<SftpControl>) {
        let hung = Arc::new(AtomicBool::new(false));
        let line = Line {
            stream: channel.into_stream(),
            hung: hung.clone(),
        };
        let fs = Fs {
            config,
            control,
            hung,
            handles: HashMap::new(),
            next: 0,
        };
        russh_sftp::server::run(line, fs).await;
    }

    struct Line {
        stream: russh::ChannelStream<Msg>,
        hung: Arc<AtomicBool>,
    }

    impl Line {
        fn hung(&self) -> Poll<io::Result<()>> {
            match self.hung.load(Ordering::SeqCst) {
                true => Poll::Ready(Err(io::ErrorKind::BrokenPipe.into())),
                false => Poll::Ready(Ok(())),
            }
        }
    }

    impl AsyncRead for Line {
        fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.stream).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for Line {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
            std::task::ready!(self.hung())?;
            Pin::new(&mut self.stream).poll_write(cx, buf)
        }

        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            std::task::ready!(self.hung())?;
            Pin::new(&mut self.stream).poll_flush(cx)
        }

        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Pin::new(&mut self.stream).poll_shutdown(cx)
        }
    }

    enum Open {
        File(tokio::fs::File, String),
        Dir(Vec<File>),
    }

    struct Fs {
        config: SftpConfig,
        control: Arc<SftpControl>,
        hung: Arc<AtomicBool>,
        handles: HashMap<Vec<u8>, Open>,
        next: u64,
    }

    type Reply<T> = Result<T, StatusReply>;

    fn status(error: io::Error) -> StatusReply {
        match error.kind() {
            io::ErrorKind::NotFound => StatusCode::NoSuchFile.into(),
            io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied.into(),
            _ => StatusCode::Failure.with_message(error.to_string()),
        }
    }

    fn ok(id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".to_owned(),
            language_tag: "en-US".to_owned(),
        }
    }

    fn attrs(id: u32, metadata: io::Result<std::fs::Metadata>) -> Reply<Attrs> {
        Ok(Attrs {
            id,
            attrs: (&metadata.map_err(status)?).into(),
        })
    }

    #[cfg(unix)]
    fn permissions(attrs: &FileAttributes) -> Option<std::fs::Permissions> {
        attrs.permissions.map(|mode| std::fs::Permissions::from_mode(mode & 0o7777))
    }

    #[cfg(windows)]
    fn permissions(_: &FileAttributes) -> Option<std::fs::Permissions> {
        None
    }

    #[cfg(unix)]
    fn local(path: &SftpString) -> PathBuf {
        AsRef::<Path>::as_ref(path).to_owned()
    }

    #[cfg(windows)]
    fn local(path: &SftpString) -> PathBuf {
        let path = path.to_string_lossy();
        path.strip_prefix('/').filter(|path| path.get(1..2) == Some(":")).unwrap_or(&path).into()
    }

    #[cfg(unix)]
    fn wire(path: PathBuf) -> SftpString {
        path.into()
    }

    #[cfg(windows)]
    fn wire(path: PathBuf) -> SftpString {
        format!("/{}", path.to_string_lossy().replace('\\', "/")).into()
    }

    fn strings(mut data: &[u8]) -> Reply<Vec<SftpString>> {
        let mut strings = Vec::new();
        while !data.is_empty() {
            let len = data.get(..4).map(|len| u32::from_be_bytes(len.try_into().unwrap()) as usize);
            let Some(string) = len.and_then(|len| data.get(4..4 + len)) else {
                return Err(StatusCode::BadMessage.into());
            };
            strings.push(SftpString::from(string));
            data = &data[4 + string.len()..];
        }
        Ok(strings)
    }

    impl Fs {
        async fn begin(&self, op: &str, paths: &[&SftpString]) -> Reply<bool> {
            if op != "read" && op != "write" {
                let line = std::iter::once(op.to_owned()).chain(paths.iter().map(|path| path.to_string_lossy().into_owned()));
                self.control.ops.lock().unwrap().push(line.collect::<Vec<_>>().join(" "));
            }
            match self.control.fault(op) {
                None => Ok(false),
                Some(Fault::Fail) => Err(StatusCode::Failure.with_message("injected failure")),
                Some(Fault::HangUp { done: true }) => Ok(true),
                Some(Fault::HangUp { done: false }) => {
                    self.hung.store(true, Ordering::SeqCst);
                    Err(StatusCode::Failure.into())
                }
                Some(Fault::Stall) => {
                    let _ = self.control.ended.subscribe().wait_for(|ended| *ended).await;
                    Err(StatusCode::Failure.into())
                }
            }
        }

        async fn gate(&self) {
            let held = self
                .control
                .hold
                .lock()
                .unwrap()
                .as_ref()
                .filter(|hold| self.control.moved() >= hold.after)
                .map(|hold| hold.gate.clone());
            if let Some(mut gate) = held {
                let _ = gate.wait_for(|open| *open).await;
            }
        }

        fn moved(&self, bytes: usize) {
            self.control.moved.fetch_add(bytes as u64, Ordering::SeqCst);
        }

        fn after<T>(&self, hang: bool, reply: T) -> T {
            if hang {
                self.hung.store(true, Ordering::SeqCst);
            }
            reply
        }

        fn normalize(&self, base: &Path, path: &SftpString) -> Reply<PathBuf> {
            let mut resolved = lexical(base, &local(path));
            for (prefix, fixture) in [("/proc", &self.config.proc), ("/sys", &self.config.sys)] {
                if let Some(fixture) = fixture
                    && let Ok(inside) = resolved.strip_prefix(prefix)
                {
                    resolved = fixture.join(inside);
                }
            }
            if let Some(mount) = &self.config.mount {
                let inside = resolved.strip_prefix(mount).map_err(|_| StatusReply::from(StatusCode::PermissionDenied))?;
                resolved = self.config.root.join(inside);
            }
            match resolved.starts_with(&self.config.root) {
                true => Ok(resolved),
                false => Err(StatusCode::PermissionDenied.into()),
            }
        }

        async fn follow(&self, path: PathBuf) -> Reply<PathBuf> {
            let (Ok(real), Ok(root)) = (tokio::fs::canonicalize(&path).await, tokio::fs::canonicalize(&self.config.root).await) else {
                return Ok(path);
            };
            let Ok(inside) = real.strip_prefix(&root) else {
                return Err(StatusCode::PermissionDenied.into());
            };
            let mut followed = self.config.root.clone();
            followed.extend(inside.components());
            Ok(followed)
        }

        fn resolve(&self, path: &SftpString) -> Reply<PathBuf> {
            match path.first() {
                Some(b'/') => self.normalize(Path::new("/"), path),
                _ => Err(StatusCode::PermissionDenied.into()),
            }
        }

        async fn lset(&self, path: &SftpString, attrs: &FileAttributes) -> Reply<()> {
            let path = self.resolve(path)?;
            if tokio::fs::symlink_metadata(&path).await.map_err(status)?.is_symlink() {
                return Err(StatusCode::Failure.with_message("Operation not supported"));
            }
            if let Some(permissions) = permissions(attrs) {
                tokio::fs::set_permissions(path, permissions).await.map_err(status)?;
            }
            Ok(())
        }

        fn insert(&mut self, id: u32, open: Open) -> Handle {
            self.next += 1;
            let handle = self.next.to_string().into_bytes();
            self.handles.insert(handle.clone(), open);
            Handle {
                id,
                handle: SftpHandle::from(handle),
            }
        }

        fn file(&mut self, handle: &SftpHandle) -> Reply<&mut tokio::fs::File> {
            match self.handles.get_mut(handle.as_bytes()) {
                Some(Open::File(file, _)) => Ok(file),
                _ => Err(StatusCode::Failure.with_message("no such file handle")),
            }
        }

        async fn open_file(&self, path: &SftpString, flags: OpenFlags, attrs: &FileAttributes) -> Reply<tokio::fs::File> {
            let path = self.resolve(path)?;
            let mut options = std::fs::OpenOptions::from(flags);
            #[cfg(unix)]
            if let Some(mode) = attrs.permissions {
                options.mode(mode & 0o7777);
            }
            tokio::fs::OpenOptions::from(options).open(path).await.map_err(status)
        }

        async fn list(&self, path: &SftpString) -> Reply<Vec<File>> {
            let dir = self.resolve(path)?;
            let mut reading = tokio::fs::read_dir(&dir).await.map_err(status)?;
            let here: FileAttributes = (&tokio::fs::metadata(&dir).await.map_err(status)?).into();
            let mut files = Vec::new();
            while let Some(entry) = reading.next_entry().await.map_err(status)? {
                let name = entry.file_name().to_string_lossy().into_owned();
                files.push(File::new(name, (&entry.metadata().await.map_err(status)?).into()));
            }
            for (_, name) in self.control.extra.lock().unwrap().iter().filter(|(extra, _)| *extra == dir) {
                let attrs = FileAttributes {
                    size: Some(0),
                    permissions: Some(0o100644),
                    ..FileAttributes::empty()
                };
                files.push(File::new(name.clone(), attrs));
            }
            files.extend([File::new(".", here.clone()), File::new("..", here)]);
            Ok(files)
        }

        async fn rename_to(&self, from: &SftpString, to: &SftpString, replace: bool) -> Reply<()> {
            let (from, to) = (self.resolve(from)?, self.resolve(to)?);
            if !replace && tokio::fs::symlink_metadata(&to).await.is_ok() {
                return Err(StatusCode::Failure.with_message("target exists"));
            }
            tokio::fs::rename(from, to).await.map_err(status)
        }

        async fn sync(&mut self, handle: &SftpHandle) -> Reply<()> {
            self.file(handle)?.sync_all().await.map_err(status)
        }

        fn space(&self, id: u32, path: &SftpString) -> Reply<Packet> {
            let path = self.resolve(path)?;
            let spaces = self.control.spaces.lock().unwrap();
            let Some((_, [fragment, blocks, free, available, fs_id])) = spaces.iter().find(|(known, _)| *known == path) else {
                return Err(StatusCode::Failure.with_message("no space registered"));
            };
            let statvfs = Statvfs {
                block_size: *fragment,
                fragment_size: *fragment,
                blocks: *blocks,
                blocks_free: *free,
                blocks_avail: *available,
                inodes: 0,
                inodes_free: 0,
                inodes_avail: 0,
                fs_id: *fs_id,
                flags: 0,
                name_max: 255,
            };
            let data = russh_sftp::ser::to_bytes(&statvfs).map_err(|error| StatusCode::Failure.with_message(error.to_string()))?;
            Ok(ExtendedReply { id, data: data.to_vec() }.into())
        }
    }

    impl Handler for Fs {
        type Error = StatusReply;

        fn unimplemented(&self) -> StatusReply {
            StatusCode::OpUnsupported.into()
        }

        async fn init(&mut self, _version: u32, _extensions: HashMap<String, String>) -> Reply<Version> {
            let mut version = Version::new();
            let named = [
                (POSIX_RENAME, self.config.posix_rename),
                (FSYNC, self.config.fsync),
                (LSETSTAT, self.config.lsetstat),
            ];
            for (name, on) in named {
                if on {
                    version.extensions.insert(name.to_owned(), "1".to_owned());
                }
            }
            if let Some(statvfs) = &self.config.statvfs {
                version.extensions.insert(STATVFS.to_owned(), statvfs.clone());
            }
            Ok(version)
        }

        async fn open(&mut self, id: u32, filename: SftpString, pflags: OpenFlags, attrs: FileAttributes) -> Reply<Handle> {
            let hang = self.begin("open", &[&filename]).await?;
            let opened = self.open_file(&filename, pflags, &attrs).await;
            let reply = opened.map(|file| self.insert(id, Open::File(file, filename.to_string_lossy().into_owned())));
            self.after(hang, reply)
        }

        async fn close(&mut self, id: u32, handle: SftpHandle) -> Reply<Status> {
            let hang = self.begin("close", &[]).await?;
            let reply = match self.handles.remove(handle.as_bytes()) {
                Some(_) => Ok(ok(id)),
                None => Err(StatusCode::Failure.with_message("no such handle")),
            };
            self.after(hang, reply)
        }

        async fn read(&mut self, id: u32, handle: SftpHandle, offset: u64, len: u32) -> Reply<Data> {
            let path = match self.handles.get(handle.as_bytes()) {
                Some(Open::File(_, path)) => path.clone(),
                _ => String::new(),
            };
            self.control.reads.lock().unwrap().push((path.clone(), offset, len));
            self.gate().await;
            let hang = self.begin("read", &[]).await?;
            if self.control.failed_read(&path) {
                return Err(StatusCode::Failure.with_message("injected failure"));
            }
            let len = self.control.short.lock().unwrap().map_or(len, |max| len.min(max));
            let reply = async {
                let file = self.file(&handle)?;
                file.seek(io::SeekFrom::Start(offset)).await.map_err(status)?;
                let mut data = Vec::new();
                file.take(u64::from(len)).read_to_end(&mut data).await.map_err(status)?;
                self.moved(data.len());
                match data.is_empty() {
                    true => Err(StatusCode::Eof.into()),
                    false => Ok(Data { id, data }),
                }
            }
            .await;
            self.after(hang, reply)
        }

        async fn write(&mut self, id: u32, handle: SftpHandle, offset: u64, data: Vec<u8>) -> Reply<Status> {
            self.gate().await;
            let hang = self.begin("write", &[]).await?;
            let reply = async {
                let file = self.file(&handle)?;
                file.seek(io::SeekFrom::Start(offset)).await.map_err(status)?;
                file.write_all(&data).await.map_err(status)?;
                file.flush().await.map_err(status)?;
                self.moved(data.len());
                Ok(ok(id))
            }
            .await;
            self.after(hang, reply)
        }

        async fn lstat(&mut self, id: u32, path: SftpString) -> Reply<Attrs> {
            let hang = self.begin("lstat", &[&path]).await?;
            let reply = match self.resolve(&path) {
                Ok(path) => attrs(id, tokio::fs::symlink_metadata(path).await),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Reply<Attrs> {
            let hang = self.begin("fstat", &[]).await?;
            let special = match self.handles.get(handle.as_bytes()) {
                Some(Open::File(_, path)) if path.starts_with("/proc/") => Some(0),
                Some(Open::File(_, path)) if path.starts_with("/sys/") => Some(4096),
                _ => None,
            };
            let reply = match self.file(&handle) {
                Ok(file) => attrs(id, file.metadata().await).map(|mut reply| {
                    reply.attrs.size = special.or(reply.attrs.size);
                    reply
                }),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn setstat(&mut self, id: u32, path: SftpString, attrs: FileAttributes) -> Reply<Status> {
            let hang = self.begin("setstat", &[&path]).await?;
            let reply = async {
                let path = self.resolve(&path)?;
                if let Some(permissions) = permissions(&attrs) {
                    tokio::fs::set_permissions(path, permissions).await.map_err(status)?;
                }
                Ok(ok(id))
            }
            .await;
            self.after(hang, reply)
        }

        async fn fsetstat(&mut self, id: u32, handle: SftpHandle, attrs: FileAttributes) -> Reply<Status> {
            let hang = self.begin("fsetstat", &[]).await?;
            let reply = async {
                let file = self.file(&handle)?;
                if let Some(permissions) = permissions(&attrs) {
                    file.set_permissions(permissions).await.map_err(status)?;
                }
                #[cfg(unix)]
                if attrs.uid.is_some() {
                    std::os::unix::fs::fchown(file, attrs.uid, attrs.gid).map_err(status)?;
                }
                Ok(ok(id))
            }
            .await;
            self.after(hang, reply)
        }

        async fn opendir(&mut self, id: u32, path: SftpString) -> Reply<Handle> {
            let hang = self.begin("opendir", &[&path]).await?;
            let listed = self.list(&path).await;
            let reply = listed.map(|files| self.insert(id, Open::Dir(files)));
            self.after(hang, reply)
        }

        async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Reply<Name> {
            let hang = self.begin("readdir", &[]).await?;
            let batch = self.control.batch.lock().unwrap().unwrap_or(2);
            let reply = match self.handles.get_mut(handle.as_bytes()) {
                Some(Open::Dir(files)) if files.is_empty() => Err(StatusCode::Eof.into()),
                Some(Open::Dir(files)) => Ok(Name {
                    id,
                    files: files.drain(..files.len().min(batch)).collect(),
                }),
                _ => Err(StatusCode::Failure.with_message("no such directory handle")),
            };
            self.after(hang, reply)
        }

        async fn remove(&mut self, id: u32, filename: SftpString) -> Reply<Status> {
            let hang = self.begin("remove", &[&filename]).await?;
            let reply = match self.resolve(&filename) {
                Ok(path) => tokio::fs::remove_file(path).await.map(|()| ok(id)).map_err(status),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn mkdir(&mut self, id: u32, path: SftpString, attrs: FileAttributes) -> Reply<Status> {
            let hang = self.begin("mkdir", &[&path]).await?;
            let mut builder = tokio::fs::DirBuilder::new();
            #[cfg(unix)]
            builder.mode(attrs.permissions.map_or(0o777, |mode| mode & 0o7777));
            let reply = match self.resolve(&path) {
                Ok(path) => builder.create(path).await.map(|()| ok(id)).map_err(status),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn rmdir(&mut self, id: u32, path: SftpString) -> Reply<Status> {
            let hang = self.begin("rmdir", &[&path]).await?;
            let reply = match self.resolve(&path) {
                Ok(path) => tokio::fs::remove_dir(path).await.map(|()| ok(id)).map_err(status),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn realpath(&mut self, id: u32, path: SftpString) -> Reply<Name> {
            let hang = self.begin("realpath", &[&path]).await?;
            let base = match path.first() {
                Some(b'/') => PathBuf::from("/"),
                _ => self.config.mount.as_ref().unwrap_or(&self.config.root).clone(),
            };
            let reply = match self.normalize(&base, &path) {
                Ok(path) => self.follow(path).await.map(|path| {
                    let shown = match &self.config.mount {
                        Some(mount) => mount.join(path.strip_prefix(&self.config.root).unwrap()),
                        None => path,
                    };
                    Name {
                        id,
                        files: vec![File::dummy(wire(shown))],
                    }
                }),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn stat(&mut self, id: u32, path: SftpString) -> Reply<Attrs> {
            let hang = self.begin("stat", &[&path]).await?;
            let reply = match self.resolve(&path) {
                Ok(path) => attrs(id, tokio::fs::metadata(path).await),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn rename(&mut self, id: u32, oldpath: SftpString, newpath: SftpString) -> Reply<Status> {
            let hang = self.begin("rename", &[&oldpath, &newpath]).await?;
            let reply = self.rename_to(&oldpath, &newpath, false).await.map(|()| ok(id));
            self.after(hang, reply)
        }

        async fn readlink(&mut self, id: u32, path: SftpString) -> Reply<Name> {
            let hang = self.begin("readlink", &[&path]).await?;
            let reply = match self.resolve(&path) {
                Ok(path) => tokio::fs::read_link(path).await.map_err(status).map(|target| Name {
                    id,
                    files: vec![File::dummy(wire(target))],
                }),
                Err(error) => Err(error),
            };
            self.after(hang, reply)
        }

        async fn extended(&mut self, id: u32, request: String, data: Vec<u8>) -> Reply<Packet> {
            if request == LSETSTAT {
                let (path, attrs): (SftpString, FileAttributes) =
                    russh_sftp::de::from_bytes(&mut data.into()).map_err(|_| StatusCode::BadMessage.with_message("bad lsetstat"))?;
                let hang = self.begin("lsetstat", &[&path]).await?;
                let reply = match self.config.lsetstat {
                    false => Err(StatusCode::OpUnsupported.into()),
                    true => self.lset(&path, &attrs).await.map(|()| ok(id).into()),
                };
                return self.after(hang, reply);
            }
            let args = strings(&data)?;
            let (op, on) = match request.as_str() {
                POSIX_RENAME if args.len() == 2 => ("posix-rename", self.config.posix_rename),
                FSYNC if args.len() == 1 => ("fsync", self.config.fsync),
                STATVFS if args.len() == 1 => ("statvfs", self.config.statvfs.is_some()),
                _ => return Err(StatusCode::OpUnsupported.into()),
            };
            let paths = if op == "fsync" { Vec::new() } else { args.iter().collect() };
            let hang = self.begin(op, &paths).await?;
            let reply = match (on, op) {
                (false, _) => Err(StatusCode::OpUnsupported.into()),
                (true, "fsync") => self.sync(&SftpHandle::from(args[0].as_bytes())).await.map(|()| ok(id).into()),
                (true, "statvfs") => self.space(id, &args[0]),
                (true, _) => self.rename_to(&args[0], &args[1], true).await.map(|()| ok(id).into()),
            };
            self.after(hang, reply)
        }
    }
}
