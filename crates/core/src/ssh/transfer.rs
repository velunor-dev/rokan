//! Resumable uploads and downloads over shared SFTP.
//!
//! Pin reconnects and remote discard to the original route revisions. Keep the source
//! baseline and resolved target claim across retries. Only progress beyond the best
//! offset at a previous loss earns a new retry round. Data can flow while locked,
//! but reconnects and checksum channels wait. Started can recur with a new offset.
//!
//! Check upload sources before opening (a FIFO can block) and again on the handle.
//! A part that is not a regular file is removed and created anew, never resumed.
//! Require matching SHA-256 prefixes and verify
//! the whole file before publication if any resume was partial. An unavailable hash
//! means restart at preparation but keep the part at final verification. Recheck an
//! existing upload target against expect just before replacement. If a rename reply
//! is lost and the part is gone, confirm by content before reporting success.
//! The SFTP server of Windows lets nobody read a file that it has open for writing, so there the part
//! is closed while the whole file is verified.
//!
//! Record leftovers before dispatching a create that can outlive cancellation. Flush
//! even interrupted downloads before handing off the part. Stop attempts cleanup,
//! pause and drop keep the part. Do not interrupt publication. Stopping during recovery
//! from a lost rename reply can leave publication unreported. Release claims before
//! Finished. Stop and discard only remove a part with no other retained owner. Keep
//! discard's claim through removal even if its caller goes away.
//! shortcut: a transfer that never resumed is not hashed, so a rewrite of the source that keeps its
//! size and modification time (whole seconds on a download) goes unnoticed; hash it when that matters.
//! shortcut: the checksum command and the SFTP session may see different file trees (an SFTP
//! server confined to its own root), and resuming trusts the file at the same path as the command
//! sees it; read the part back over SFTP if such servers matter.
//! A replaced file keeps its owner and group where the server allows it, which for anyone but root
//! is at most the group. Its part stays private until it has changed hands. Without the group,
//! only what group and others both had is left to them, or the content would open to new readers.
//! shortcut: the rename replaces the target's inode, so an owner that the user may not set, ACLs,
//! extended attributes, hard links and special mode bits are not kept, and the directory must be
//! writable; write in place once users need those kept.
//! shortcut: `<target>.rokan-part` belongs to Rokan; whatever already has that name is taken for an
//! old part file, and a target with that suffix is refused; pick a name that can be told apart if
//! users keep such files.
//! shortcut: the part file is opened by path after the `lstat`, so in a directory others can write
//! it can be swapped for a symbolic link in between (SFTP v3 has no `O_NOFOLLOW`); use a server
//! extension that refuses links if one becomes available.
//! shortcut: off Unix the resumed local part is reopened by path without refusing links, so in a
//! directory others can write it can be swapped for one between the check and the open.
//! Use `FILE_FLAG_OPEN_REPARSE_POINT` and check the handle when resuming in shared Windows directories.
//! shortcut: the set of targets in transfer covers only this process, and a remote target only one
//! connection profile; share it across processes or profiles if two of them write the same file.
//! shortcut: the claim `discard` takes covers only this process, so it deletes a part another Rokan
//! process is resuming at that moment; solve it together with sharing the set of targets across
//! processes.
//! shortcut: on macOS and Windows the local claim folds case with `to_lowercase` whatever the
//! volume, so on a case-sensitive volume two names differing only by case in flight together get
//! a spurious `Busy`, and names equal only after Unicode normalization are not caught; fold with
//! the volume's own rules when that matters.
//! shortcut: the same case collision on a case-insensitive server is not caught for uploads, since
//! the server's rules are not visible over SFTP v3; claim by the server's file identity once it is.
//! shortcut: on a local file system without hard links, publishing without `overwrite` checks that
//! the target is absent and then renames, so a file appearing between the two is replaced; use a
//! no-replace rename (`renameat2`, `renamex_np`) once such file systems matter.
//! shortcut: targets are told apart by resolved path, so hard links to one file from different
//! directories are two targets; compare device and inode once the server reports them.
//! shortcut: `expect` compares size and whole-second modification time, so a change that keeps the
//! size within the same second, or one landing between the last `stat` and the rename, is replaced;
//! compare contents or use a server-side conditional rename if one becomes available.
//! shortcut: `fsync` only makes the file's contents durable, not the rename after a power loss;
//! sync the directory when a server offers a way to.

use std::ffi::OsStr;
use std::fmt;
use std::io::{self, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, SystemTime};

use rokan_ssh::channel::ChannelError;
use rokan_ssh::sftp::{CopyError, Extension, Handle, Kind, Metadata, Sftp, SftpError};
use rokan_ssh::transport::Disconnect;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::checksum;
use super::limit::{TRANSFERS, Throttled};
use super::manager::{Attached, ConnectionManager, Entry, Key};
use super::path::windows_target;
use super::reconnect::{self, Link, Round};
use super::{ManagerError, Mode, SessionEvent};
use crate::connections::ConnectionError;

#[derive(Debug)]
pub enum FileError {
    Connection(ManagerError),
    Remote(SftpError),
    Local(io::ErrorKind),
    Invalid(&'static str),
    Exists,
    NotAFile,
    Busy,
    CannotReplace,
    SourceChanged,
    Mismatch,
    Unverified,
    Unconfirmed,
    TooMany,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferRequest {
    pub id: Uuid,
    pub connection: Uuid,
    pub direction: Direction,
    pub local: PathBuf,
    pub remote: String,
    pub overwrite: bool,
    pub route: Option<Route>,
    pub expect: Option<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route(pub Vec<(Uuid, u64)>);

#[derive(Debug)]
pub struct Leftover {
    claim: Claim,
    part: Spot,
}

#[derive(Default)]
pub(super) struct Owners {
    active: bool,
    retained: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferProgress {
    pub moved: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discarded {
    Unverifiable,
    Mismatch,
}

#[derive(Debug)]
pub enum TransferEvent {
    Started { total: u64, offset: u64, discarded: Option<Discarded> },
    Verifying,
    Session(SessionEvent),
    Finished(Result<(), FileError>),
}

pub struct RunningTransfer {
    progress: Arc<Progress>,
    left: Arc<Mutex<Option<Leftover>>>,
    stop: watch::Sender<Halt>,
    task: JoinHandle<()>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Remote(Uuid, String),
    Local(PathBuf),
}

#[derive(Default)]
struct Progress {
    moved: AtomicU64,
    total: AtomicU64,
}

struct Job {
    manager: Arc<ConnectionManager>,
    request: TransferRequest,
    mode: Mode,
    events: Box<dyn Fn(TransferEvent) + Send + Sync>,
    progress: Arc<Progress>,
    left: Arc<Mutex<Option<Leftover>>>,
    control: watch::Sender<()>,
    gave_up: mpsc::UnboundedSender<ManagerError>,
    key: OnceLock<Key>,
}

type Attachment = Attached<Arc<Sftp>>;

struct Run {
    best: u64,
    round: Option<Round>,
    gave_up: mpsc::UnboundedReceiver<ManagerError>,
    resumed: bool,
    partial: bool,
    publishing: bool,
}

struct Upload {
    source: tokio::fs::File,
    base: (u64, SystemTime),
    dest: String,
    part: String,
    replaced: Option<Metadata>,
    wanted: u32,
}

struct Download {
    handle: Option<Handle>,
    base: (Option<u64>, Option<u64>),
    size: u64,
    dest: PathBuf,
    part: PathBuf,
    existed: bool,
    wanted: u32,
}

#[derive(Debug)]
struct Claim {
    manager: Weak<ConnectionManager>,
    target: Target,
    active: bool,
}

struct Part {
    at: At,
    claim: Claim,
}

enum At {
    Remote(Arc<Sftp>, String),
    Local(PathBuf),
}

#[derive(Debug)]
enum Spot {
    Remote(Uuid, Key, String),
    Local(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Halt {
    Running,
    Paused,
    Stopped,
}

struct Stop(watch::Receiver<Halt>);

struct Cancel(Arc<AtomicBool>);

enum End {
    Failed(FileError),
    Stopped,
}

const PART: &str = ".rokan-part";
const CLEANUP: Duration = Duration::from_secs(5);

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::Connection(error) => error.fmt(f),
            FileError::Remote(error) => write!(f, "SFTP: {error:?}"),
            FileError::Local(kind) => write!(f, "local file: {kind}"),
            FileError::Invalid(what) => write!(f, "invalid request: {what}"),
            FileError::Exists => f.write_str("the target already exists"),
            FileError::NotAFile => f.write_str("not a regular file"),
            FileError::Busy => f.write_str("another transfer is writing this target"),
            FileError::CannotReplace => f.write_str("this server cannot replace an existing file"),
            FileError::SourceChanged => f.write_str("the source changed during the transfer"),
            FileError::Mismatch => f.write_str("the resumed file does not match the source"),
            FileError::Unverified => f.write_str("the resumed file could not be verified"),
            FileError::Unconfirmed => f.write_str("the server did not confirm whether the file was replaced"),
            FileError::TooMany => f.write_str("too many entries"),
        }
    }
}

impl std::error::Error for FileError {}

impl From<ManagerError> for FileError {
    fn from(error: ManagerError) -> Self {
        FileError::Connection(error)
    }
}

impl From<SftpError> for FileError {
    fn from(error: SftpError) -> Self {
        match error {
            SftpError::TooMany => FileError::TooMany,
            error => FileError::Remote(error),
        }
    }
}

impl<E: Into<FileError>> From<E> for End {
    fn from(error: E) -> Self {
        End::Failed(error.into())
    }
}

impl RunningTransfer {
    pub fn progress(&self) -> TransferProgress {
        TransferProgress {
            moved: self.progress.moved.load(Ordering::Relaxed),
            total: self.progress.total.load(Ordering::Relaxed),
        }
    }

    pub async fn pause(mut self) -> Option<Leftover> {
        self.halt(Halt::Paused).await;
        self.left.lock().unwrap().take()
    }

    pub async fn stop(mut self) {
        self.halt(Halt::Stopped).await;
    }

    async fn halt(&mut self, halt: Halt) {
        self.stop.send_replace(halt);
        if let Err(error) = (&mut self.task).await
            && error.is_panic()
        {
            std::panic::resume_unwind(error.into_panic());
        }
    }
}

impl Claim {
    fn new(manager: &Arc<ConnectionManager>, target: Target) -> Option<Claim> {
        let mut transfers = manager.transfers.lock().unwrap();
        let owners = transfers.entry(target.clone()).or_default();
        if owners.active {
            return None;
        }
        owners.active = true;
        Some(Claim {
            manager: Arc::downgrade(manager),
            target,
            active: true,
        })
    }

    fn retain(&self, manager: &Arc<ConnectionManager>) -> Claim {
        let target = self.target.clone();
        manager.transfers.lock().unwrap().entry(target.clone()).or_default().retained += 1;
        Claim {
            manager: Arc::downgrade(manager),
            target,
            active: false,
        }
    }

    fn for_discard(&mut self, manager: &Arc<ConnectionManager>) -> Result<bool, FileError> {
        let mut transfers = manager.transfers.lock().unwrap();
        let owners = transfers.get_mut(&self.target).ok_or(FileError::Busy)?;
        if owners.active != self.active || !self.manager.ptr_eq(&Arc::downgrade(manager)) {
            return Err(FileError::Busy);
        }
        if !self.active {
            owners.retained -= 1;
        }
        if owners.retained > 0 {
            owners.active = false;
            self.manager = Weak::new();
            return Ok(false);
        }
        owners.active = true;
        self.active = true;
        Ok(true)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let Some(manager) = self.manager.upgrade() else { return };
        let mut transfers = manager.transfers.lock().unwrap();
        if let Some(owners) = transfers.get_mut(&self.target) {
            if self.active {
                owners.active = false;
            } else {
                owners.retained -= 1;
            }
            if !owners.active && owners.retained == 0 {
                transfers.remove(&self.target);
            }
        }
    }
}

impl Part {
    async fn remove(&self) {
        match &self.at {
            At::Remote(sftp, path) if !sftp.is_closed() => {
                let _ = sftp.remove(path).await;
            }
            At::Remote(..) => {}
            At::Local(path) => {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Stop {
    async fn or<T>(&mut self, work: impl Future<Output = T>) -> Result<T, End> {
        tokio::select! {
            biased;
            _ = self.0.wait_for(|halt| *halt != Halt::Running) => Err(End::Stopped),
            done = work => Ok(done),
        }
    }
}

impl Link for Job {
    type Live = Attachment;

    fn connection(&self) -> Uuid {
        self.request.connection
    }

    fn manager(&self) -> &Arc<ConnectionManager> {
        &self.manager
    }

    fn control(&self) -> &watch::Sender<()> {
        &self.control
    }

    fn emit(&self, event: SessionEvent) {
        match event {
            SessionEvent::ReconnectFailed(error) => {
                let _ = self.gave_up.send(error);
            }
            event => (self.events)(TransferEvent::Session(event)),
        }
    }

    fn gives_up(&self, error: &ManagerError) -> bool {
        matches!(
            error,
            ManagerError::Profile(ConnectionError::Incomplete { .. } | ConnectionError::RouteChanged) | ManagerError::HostKeyUnexpected { .. }
        )
    }

    async fn open(self: &Arc<Self>, mode: Mode) -> Result<Attachment, ManagerError> {
        self.manager.sftp_attached(self.request.connection, self.key.get(), mode).await
    }
}

impl Run {
    fn new(gave_up: mpsc::UnboundedReceiver<ManagerError>) -> Run {
        Run {
            best: 0,
            round: None,
            gave_up,
            resumed: false,
            partial: false,
            publishing: false,
        }
    }

    fn resumed_at(&mut self, offset: u64, size: u64) {
        self.resumed |= offset > 0;
        self.partial |= offset > 0 && offset < size;
    }

    async fn reconnect(&mut self, job: &Arc<Job>, stop: &mut Stop, live: &mut Attachment, slot: &mut Option<Part>) -> Result<(), End> {
        let moved = job.progress.moved.load(Ordering::Relaxed);
        log::warn!(target: "transfer", "retry id={} conn={} moved={moved}", job.request.id, job.request.connection);
        let round = match &mut self.round {
            Some(round) if moved <= self.best => {
                round.failed(ManagerError::Channel(ChannelError::TransportLost));
                round
            }
            round => {
                self.best = moved;
                let recorded = live.closed.borrow().clone();
                let reason = match recorded {
                    Some(reason) => reason,
                    None if live.held.is_closed() => Disconnect::Io("sftp session closed".to_owned()),
                    None => stop.or(reconnect::lost(live.closed.clone())).await?,
                };
                round.insert(Round::start(&**job, reason))
            }
        };
        let gave_up = &mut self.gave_up;
        let next = async {
            tokio::select! {
                next = round.next(job) => Ok(next),
                Some(error) = gave_up.recv() => Err(error),
            }
        };
        let next = stop.or(next).await?.map_err(FileError::Connection)?;
        if let Some(Part { at: At::Remote(sftp, _), .. }) = slot {
            *sftp = next.held.clone();
        }
        *live = next;
        (job.events)(TransferEvent::Session(SessionEvent::Reconnected));
        Ok(())
    }
}

impl ConnectionManager {
    pub fn start_transfer(self: &Arc<Self>, request: TransferRequest, mode: Mode, events: Box<dyn Fn(TransferEvent) + Send + Sync>) -> RunningTransfer {
        let progress = Arc::new(Progress::default());
        let left = Arc::default();
        let (stop, stopped) = watch::channel(Halt::Running);
        let (gave_up, failures) = mpsc::unbounded_channel();
        let job = Arc::new(Job {
            manager: self.clone(),
            request,
            mode,
            events,
            progress: progress.clone(),
            left: Arc::clone(&left),
            control: watch::Sender::new(()),
            gave_up,
            key: OnceLock::new(),
        });
        if let Some(Route(key)) = &job.request.route {
            let _ = job.key.set(key.clone());
        }
        let task = self.runtime.spawn(run(job, Stop(stopped), failures));
        RunningTransfer { progress, left, stop, task }
    }

    pub async fn discard(self: &Arc<Self>, left: Leftover) -> Result<(), FileError> {
        match self.runtime.spawn(remove_leftover(self.clone(), left)).await {
            Ok(done) => done,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => Err(FileError::Remote(SftpError::Closed)),
        }
    }
}

async fn remove_leftover(manager: Arc<ConnectionManager>, mut left: Leftover) -> Result<(), FileError> {
    if !left.claim.for_discard(&manager)? {
        return Ok(());
    }
    match left.part {
        Spot::Remote(connection, route, path) => {
            let live = manager.sftp_attached(connection, Some(&route), Mode::NonInteractive).await?;
            let removed = match live.held.lstat(&path).await {
                Ok(found) if found.kind == Kind::File => live.held.remove(&path).await,
                found => found.map(drop),
            };
            match removed {
                Ok(()) | Err(SftpError::NotFound) => Ok(()),
                Err(error) => Err(error.into()),
            }
        }
        Spot::Local(path) => {
            let removed = match tokio::fs::symlink_metadata(&path).await {
                Ok(found) if found.is_file() => tokio::fs::remove_file(&path).await,
                found => found.map(drop),
            };
            match removed {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(local(error)),
                _ => Ok(()),
            }
        }
    }
}

async fn run(job: Arc<Job>, mut stop: Stop, gave_up: mpsc::UnboundedReceiver<ManagerError>) {
    let started = std::time::Instant::now();
    let id = job.request.id;
    let conn = job.request.connection;
    log::info!(target: "transfer", "start id={id} conn={conn} direction={:?}", job.request.direction);
    log::debug!(target: "transfer", "id={id} conn={conn} remote={:?}", job.request.remote);
    let mut part = None;
    let ended = match job.request.direction {
        Direction::Upload => upload(&job, &mut stop, &mut part, gave_up).await,
        Direction::Download => download(&job, &mut stop, &mut part, gave_up).await,
    };
    let elapsed = started.elapsed().as_millis();
    let bytes = job.progress.moved.load(Ordering::Relaxed);
    let finished = match ended {
        Ok(()) => {
            log::info!(target: "transfer", "finished id={id} conn={conn} bytes={bytes} elapsed_ms={elapsed}");
            Ok(())
        }
        Err(End::Failed(error)) => {
            match &error {
                FileError::Connection(_) => {}
                FileError::Remote(SftpError::Failure(_) | SftpError::Protocol(_)) => {
                    log::error!(target: "transfer", "failed id={id} conn={conn} bytes={bytes} elapsed_ms={elapsed} reason=SFTP")
                }
                _ => log::error!(target: "transfer", "failed id={id} conn={conn} bytes={bytes} elapsed_ms={elapsed} reason={error}"),
            }
            if let (FileError::Mismatch, Some(part)) = (&error, &part) {
                let _ = tokio::time::timeout(CLEANUP, part.remove()).await;
            }
            Err(error)
        }
        Err(End::Stopped) => {
            log::info!(target: "transfer", "stopped id={id} conn={conn} bytes={bytes} elapsed_ms={elapsed}");
            if let Some(mut part) = part.filter(|_| *stop.0.borrow() == Halt::Stopped) {
                job.left.lock().unwrap().take();
                if part.claim.for_discard(&job.manager).unwrap_or(false) {
                    let _ = tokio::time::timeout(CLEANUP, part.remove()).await;
                }
            }
            return;
        }
    };
    if matches!(finished, Ok(()) | Err(FileError::SourceChanged | FileError::Mismatch)) {
        job.left.lock().unwrap().take();
    }
    drop(part);
    (job.events)(TransferEvent::Finished(finished));
}

fn connection_lost(live: &Attachment, error: &FileError) -> bool {
    matches!(error, FileError::Remote(SftpError::Closed)) || live.closed.borrow().is_some() || live.held.is_closed()
}

async fn attach(job: &Job, stop: &mut Stop) -> Result<Attachment, End> {
    let live = stop.or(job.manager.sftp_attached(job.request.connection, job.key.get(), job.mode)).await??;
    job.key.get_or_init(|| live.key.clone());
    Ok(live)
}

async fn upload(job: &Arc<Job>, stop: &mut Stop, slot: &mut Option<Part>, gave_up: mpsc::UnboundedReceiver<ManagerError>) -> Result<(), End> {
    let request = &job.request;
    if !request.local.is_absolute() {
        return Err(FileError::Invalid("local").into());
    }
    let Some(target) = split_remote(&request.remote) else {
        return Err(FileError::Invalid("remote").into());
    };
    let mut live = attach(job, stop).await?;
    if live.entry.transport.windows() && !windows_target(&request.remote) {
        return Err(FileError::Invalid("remote").into());
    }
    let mut run = Run::new(gave_up);
    let mut prepared = None;
    loop {
        match send(job, stop, &live, slot, &mut prepared, &mut run, target).await {
            Err(End::Failed(error)) if connection_lost(&live, &error) => run.reconnect(job, stop, &mut live, slot).await?,
            sent => return sent,
        }
    }
}

async fn prepare_upload(job: &Job, stop: &mut Stop, live: &Attachment, slot: &mut Option<Part>, (parent, name): (&str, &str)) -> Result<Upload, End> {
    let request = &job.request;
    let sftp = &live.held;
    if !stop.or(tokio::fs::metadata(&request.local)).await?.map_err(local)?.is_file() {
        return Err(FileError::NotAFile.into());
    }
    let source = stop.or(tokio::fs::File::open(&request.local)).await?.map_err(local)?;
    let meta = stop.or(source.metadata()).await?.map_err(local)?;
    if !meta.is_file() {
        return Err(FileError::NotAFile.into());
    }
    let base = baseline(&meta).map_err(local)?;
    let (dest, mut existing) = stop.or(destination(sftp, parent, name)).await??;
    if part_named(dest.as_bytes()) {
        return Err(FileError::Invalid("remote").into());
    }
    match &existing {
        Some(found) if found.kind != Kind::File => return Err(FileError::NotAFile.into()),
        Some(found) if !request.overwrite || unexpected(request.expect, found) => return Err(FileError::Exists.into()),
        _ => {}
    }
    let claim = Claim::new(&job.manager, Target::Remote(request.connection, dest.clone())).ok_or(FileError::Busy)?;
    let part = format!("{dest}{PART}");
    *slot = Some(Part {
        at: At::Remote(sftp.clone(), part.clone()),
        claim,
    });
    let wanted = existing.as_ref().and_then(|found| found.mode).unwrap_or_else(|| mode_of(&meta)) & 0o777;
    if live.entry.transport.windows() {
        existing.iter_mut().for_each(|found| found.ids = None);
    }
    Ok(Upload {
        source,
        base,
        dest,
        part,
        replaced: existing,
        wanted,
    })
}

async fn send(
    job: &Job,
    stop: &mut Stop,
    live: &Attachment,
    slot: &mut Option<Part>,
    prepared: &mut Option<Upload>,
    run: &mut Run,
    target: (&str, &str),
) -> Result<(), End> {
    let request = &job.request;
    let sftp = &live.held;
    let up = match prepared {
        Some(up) => {
            if !stop.or(unchanged(&request.local, up.base)).await? {
                let _ = stop.or(sftp.remove(&up.part)).await?;
                return Err(FileError::SourceChanged.into());
            }
            if run.publishing {
                match stop.or(sftp.lstat(&up.part)).await? {
                    Err(SftpError::NotFound) => {
                        let size = up.base.0;
                        return match stop.or(same(job, &live.entry, &up.dest, None, &request.local, Some(size), size)).await? {
                            Ok(Some(true)) => Ok(()),
                            Err(error @ FileError::Remote(SftpError::Closed)) => Err(error.into()),
                            _ => Err(FileError::Unconfirmed.into()),
                        };
                    }
                    found => found?,
                };
                run.publishing = false;
            }
            up
        }
        None => prepared.insert(prepare_upload(job, stop, live, slot, target).await?),
    };
    let size = up.base.0;
    let (found, mode) = match stop.or(sftp.lstat(&up.part)).await? {
        Ok(found) if found.kind == Kind::File => (found.size.unwrap_or(0), found.mode),
        _ => (0, None),
    };
    let (offset, discarded) = resume_from(job, &live.entry, stop, found, size, &up.part, &request.local).await?;
    run.resumed_at(offset, size);
    *job.left.lock().unwrap() = slot.as_ref().map(|part| Leftover {
        claim: part.claim.retain(&job.manager),
        part: Spot::Remote(request.connection, live.key.clone(), up.part.clone()),
    });
    let private = up.replaced.as_ref().is_some_and(|old| old.ids.is_some());
    let handle = match offset {
        0 => stop.or(fresh(sftp, &up.part, if private { 0o600 } else { up.wanted | 0o600 })).await??,
        _ => {
            if let Some(mode) = mode.filter(|mode| mode & 0o200 == 0) {
                stop.or(sftp.set_mode(&up.part, (mode & 0o777) | 0o200)).await??;
            }
            stop.or(sftp.open_write(&up.part)).await??
        }
    };
    started(job, size, offset, discarded);
    stop.or(up.source.seek(SeekFrom::Start(offset))).await?.map_err(local)?;
    let mut source = (&mut up.source).take(size - offset);
    let copied = stop
        .or(sftp.upload(&handle, offset, &mut Throttled::new(&mut source, &TRANSFERS), &job.progress.moved))
        .await?
        .map_err(copy_error)?;
    if copied != size - offset || !unchanged(&request.local, up.base).await {
        drop(handle);
        let _ = stop.or(sftp.remove(&up.part)).await?;
        return Err(FileError::SourceChanged.into());
    }
    let handle = match run.partial {
        true if live.entry.transport.windows() => {
            stop.or(sftp.close(handle)).await??;
            verify(job, &live.entry, stop, &up.part, &request.local, size).await?;
            stop.or(sftp.open_write(&up.part)).await??
        }
        true => {
            verify(job, &live.entry, stop, &up.part, &request.local, size).await?;
            handle
        }
        false => handle,
    };
    stop.or(settle(sftp, &handle, up.replaced.as_ref(), run.resumed, up.wanted)).await??;
    stop.or(sftp.close(handle)).await??;
    if request.overwrite && request.expect.is_some() {
        match stop.or(sftp.stat(&up.dest)).await? {
            Ok(found) if found.kind != Kind::File => return Err(FileError::NotAFile.into()),
            Ok(found) if unexpected(request.expect, &found) => return Err(FileError::Exists.into()),
            Ok(_) | Err(SftpError::NotFound) => {}
            Err(error) => return Err(error.into()),
        }
    }
    run.publishing = true;
    Ok(publish(sftp, &up.part, &up.dest, request.overwrite).await?)
}

pub fn split_remote(remote: &str) -> Option<(&str, &str)> {
    let (parent, name) = remote.rsplit_once('/').filter(|_| remote.starts_with('/'))?;
    match name {
        "" | "." | ".." => None,
        _ => Some((if parent.is_empty() { "/" } else { parent }, name)),
    }
}

pub(super) fn unexpected(expect: Option<(u64, u64)>, found: &Metadata) -> bool {
    expect.is_some_and(|(size, modified)| (found.size, found.modified) != (Some(size), Some(modified)))
}

fn part_named(path: &[u8]) -> bool {
    path.to_ascii_lowercase().ends_with(PART.as_bytes())
}

pub(super) async fn destination(sftp: &Sftp, parent: &str, name: &str) -> Result<(String, Option<Metadata>), SftpError> {
    let dir = sftp.realpath(parent).await?;
    let path = format!("{}/{name}", dir.strip_suffix('/').unwrap_or(&dir));
    let found = match sftp.lstat(&path).await {
        Err(SftpError::NotFound) => return Ok((path, None)),
        found => found?,
    };
    if found.kind != Kind::Symlink {
        return Ok((path, Some(found)));
    }
    let real = sftp.realpath(&path).await?;
    match sftp.stat(&real).await {
        Err(SftpError::NotFound) => Ok((real, None)),
        found => Ok((real, Some(found?))),
    }
}

async fn fresh(sftp: &Sftp, part: &str, mode: u32) -> Result<Handle, SftpError> {
    match sftp.remove(part).await {
        Ok(()) | Err(SftpError::NotFound) => sftp.create(part, mode).await,
        Err(error) => Err(error),
    }
}

pub(super) async fn settle(sftp: &Sftp, handle: &Handle, replaced: Option<&Metadata>, resumed: bool, wanted: u32) -> Result<(), SftpError> {
    if replaced.is_some() || resumed || wanted & 0o600 != 0o600 {
        let part = sftp.fstat(handle).await?;
        let mut current = part.mode.map(|mode| mode & 0o777);
        let mut mode = if replaced.is_some() {
            Some(wanted)
        } else {
            current.map(|current| current & wanted)
        };
        let ids = replaced.and_then(|old| old.ids).zip(part.ids);
        if let Some(((uid, gid), (user, _))) = ids.filter(|(old, new)| old != new) {
            let private = Some(wanted & 0o700);
            if current != private {
                sftp.fset_mode(handle, wanted & 0o700).await?;
                current = private;
            }
            if sftp.fset_ids(handle, (uid, gid)).await.is_err() && user != uid {
                let _ = sftp.fset_ids(handle, (user, gid)).await;
            }
            if sftp.fstat(handle).await?.ids.is_none_or(|(_, group)| group != gid) {
                mode = Some((wanted & 0o700) | ((wanted >> 3 & wanted & 0o7) * 0o11));
            }
        }
        if let Some(mode) = mode.filter(|&mode| current != Some(mode)) {
            sftp.fset_mode(handle, mode).await?;
        }
    }
    if sftp.supports(Extension::Fsync) {
        sftp.sync(handle).await?;
    }
    Ok(())
}

pub(super) async fn publish(sftp: &Sftp, part: &str, dest: &str, overwrite: bool) -> Result<(), FileError> {
    if overwrite && sftp.supports(Extension::PosixRename) {
        return Ok(sftp.rename_over(part, dest).await?);
    }
    let Err(error) = sftp.rename(part, dest).await else {
        return Ok(());
    };
    match sftp.lstat(dest).await {
        Ok(_) if overwrite => Err(FileError::CannotReplace),
        Ok(_) => Err(FileError::Exists),
        Err(_) => Err(error.into()),
    }
}

async fn download(job: &Arc<Job>, stop: &mut Stop, slot: &mut Option<Part>, gave_up: mpsc::UnboundedReceiver<ManagerError>) -> Result<(), End> {
    let request = &job.request;
    let Some(target) = split_local(&request.local) else {
        return Err(FileError::Invalid("local").into());
    };
    if !request.remote.starts_with('/') {
        return Err(FileError::Invalid("remote").into());
    }
    let mut live = attach(job, stop).await?;
    let mut run = Run::new(gave_up);
    let mut prepared = None;
    loop {
        match receive(job, stop, &live, slot, &mut prepared, &mut run, target).await {
            Err(End::Failed(error)) if connection_lost(&live, &error) => run.reconnect(job, stop, &mut live, slot).await?,
            received => return received,
        }
    }
}

async fn prepare_download(job: &Job, stop: &mut Stop, sftp: &Sftp, slot: &mut Option<Part>, (parent, name): (&Path, &OsStr)) -> Result<Download, End> {
    let request = &job.request;
    let (handle, meta) = stop.or(sftp.open_file(&request.remote)).await??.ok_or(FileError::NotAFile)?;
    let Some(size) = meta.size else {
        return Err(FileError::Remote(SftpError::Protocol("no size for the source".to_owned())).into());
    };
    let (dest, existing) = stop.or(local_destination(parent, name)).await?.map_err(local)?;
    if part_named(dest.as_os_str().as_encoded_bytes()) {
        return Err(FileError::Invalid("local").into());
    }
    match &existing {
        Some(found) if !found.is_file() => return Err(FileError::NotAFile.into()),
        Some(_) if !request.overwrite => return Err(FileError::Exists.into()),
        _ => {}
    }
    let claim = Claim::new(&job.manager, Target::Local(local_key(&dest))).ok_or(FileError::Busy)?;
    let mut part = dest.clone().into_os_string();
    part.push(PART);
    let part = PathBuf::from(part);
    *slot = Some(Part {
        at: At::Local(part.clone()),
        claim,
    });
    let wanted = existing.as_ref().map(mode_of).or(meta.mode).unwrap_or(0o644) & 0o777;
    Ok(Download {
        handle: Some(handle),
        base: (meta.size, meta.modified),
        size,
        dest,
        part,
        existed: existing.is_some(),
        wanted,
    })
}

async fn receive(
    job: &Job,
    stop: &mut Stop,
    live: &Attachment,
    slot: &mut Option<Part>,
    prepared: &mut Option<Download>,
    run: &mut Run,
    target: (&Path, &OsStr),
) -> Result<(), End> {
    let request = &job.request;
    let sftp = &live.held;
    let down = match prepared {
        Some(down) => down,
        None => prepared.insert(prepare_download(job, stop, sftp, slot, target).await?),
    };
    let handle = match down.handle.take() {
        Some(handle) => handle,
        None => match stop.or(sftp.open_file(&request.remote)).await?? {
            Some((handle, now)) if (now.size, now.modified) == down.base => handle,
            _ => {
                let _ = stop.or(tokio::fs::remove_file(&down.part)).await?;
                return Err(FileError::SourceChanged.into());
            }
        },
    };
    let size = down.size;
    let (found, writable) = match stop.or(tokio::fs::symlink_metadata(&down.part)).await? {
        Ok(found) if found.is_file() => (found.len(), mode_of(&found) & 0o200 != 0),
        _ => (0, true),
    };
    let (offset, discarded) = resume_from(job, &live.entry, stop, found, size, &request.remote, &down.part).await?;
    run.resumed_at(offset, size);
    *job.left.lock().unwrap() = slot.as_ref().map(|part| Leftover {
        claim: part.claim.retain(&job.manager),
        part: Spot::Local(down.part.clone()),
    });
    let mut file = match offset {
        0 => stop.or(fresh_local(&down.part, down.wanted | 0o600)).await?,
        _ if writable => stop.or(reopen_local(&down.part)).await?,
        _ => stop.or(async { owner_write(&down.part).await.and(reopen_local(&down.part).await) }).await?,
    }
    .map_err(local)?;
    started(job, size, offset, discarded);
    let copied = stop
        .or(sftp.download(&handle, offset..size, &mut Throttled::new(&mut file, &TRANSFERS), &job.progress.moved))
        .await;
    let flushed = file.flush().await;
    stop.or(async {}).await?;
    let copied = copied?;
    flushed.map_err(local)?;
    let same = match copied {
        Err(CopyError::Short) => false,
        copied => {
            copied.map_err(copy_error)?;
            let now = stop.or(sftp.fstat(&handle)).await??;
            (now.size, now.modified) == down.base
        }
    };
    if !same {
        drop(file);
        let _ = stop.or(tokio::fs::remove_file(&down.part)).await?;
        return Err(FileError::SourceChanged.into());
    }
    let _ = stop.or(sftp.close(handle)).await?;
    if run.partial {
        verify(job, &live.entry, stop, &request.remote, &down.part, size).await?;
    }
    stop.or(finish(file, size, down.existed, run.resumed, down.wanted)).await?.map_err(local)?;
    Ok(publish_local(&down.part, &down.dest, request.overwrite).await?)
}

pub fn split_local(local: &Path) -> Option<(&Path, &OsStr)> {
    let name = local
        .file_name()
        .filter(|name| local.as_os_str().as_encoded_bytes().ends_with(name.as_encoded_bytes()))?;
    local.is_absolute().then_some((local.parent()?, name))
}

async fn local_destination(parent: &Path, name: &OsStr) -> io::Result<(PathBuf, Option<std::fs::Metadata>)> {
    let path = tokio::fs::canonicalize(parent).await?.join(name);
    let found = match tokio::fs::symlink_metadata(&path).await {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((path, None)),
        found => found?,
    };
    if !found.is_symlink() {
        return Ok((path, Some(found)));
    }
    let real = tokio::fs::canonicalize(&path).await?;
    let found = tokio::fs::metadata(&real).await?;
    Ok((real, Some(found)))
}

#[cfg(any(target_os = "macos", windows))]
fn local_key(dest: &Path) -> PathBuf {
    dest.with_file_name(dest.file_name().unwrap_or_default().to_string_lossy().to_lowercase())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn local_key(dest: &Path) -> PathBuf {
    dest.to_owned()
}

async fn fresh_local(part: &Path, mode: u32) -> io::Result<tokio::fs::File> {
    match tokio::fs::remove_file(part).await {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    create_mode(&mut options, mode);
    options.open(part).await
}

async fn owner_write(part: &Path) -> io::Result<()> {
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    no_follow(&mut options);
    let file = options.open(part).await?;
    let meta = file.metadata().await?;
    let mut permissions = meta.permissions();
    set_mode(&mut permissions, (mode_of(&meta) & 0o777) | 0o200);
    file.set_permissions(permissions).await
}

async fn reopen_local(part: &Path) -> io::Result<tokio::fs::File> {
    let mut options = tokio::fs::OpenOptions::new();
    options.append(true);
    no_follow(&mut options);
    options.open(part).await
}

async fn finish(file: tokio::fs::File, size: u64, existed: bool, resumed: bool, wanted: u32) -> io::Result<()> {
    let meta = file.metadata().await?;
    if meta.len() != size {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if existed || resumed || wanted & 0o600 != 0o600 {
        let current = mode_of(&meta) & 0o777;
        let mode = match existed {
            true => wanted,
            false => current & wanted,
        };
        if mode != current {
            let mut permissions = meta.permissions();
            set_mode(&mut permissions, mode);
            file.set_permissions(permissions).await?;
        }
    }
    file.sync_all().await
}

async fn publish_local(part: &Path, dest: &Path, overwrite: bool) -> Result<(), FileError> {
    if overwrite {
        return tokio::fs::rename(part, dest).await.map_err(local);
    }
    match tokio::fs::hard_link(part, dest).await {
        Ok(()) => {
            let _ = tokio::fs::remove_file(part).await;
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(FileError::Exists),
        Err(_) if tokio::fs::symlink_metadata(dest).await.is_ok() => Err(FileError::Exists),
        Err(_) => tokio::fs::rename(part, dest).await.map_err(local),
    }
}

fn started(job: &Job, total: u64, offset: u64, discarded: Option<Discarded>) {
    if offset > 0 {
        log::info!(target: "transfer", "resuming id={} conn={} offset={offset}", job.request.id, job.request.connection);
    }
    job.progress.total.store(total, Ordering::Relaxed);
    job.progress.moved.store(offset, Ordering::Relaxed);
    (job.events)(TransferEvent::Started { total, offset, discarded });
}

async fn resume_from(job: &Job, entry: &Entry, stop: &mut Stop, found: u64, size: u64, remote: &str, local: &Path) -> Result<(u64, Option<Discarded>), End> {
    if found == 0 {
        return Ok((0, None));
    }
    if found > size {
        return Ok((0, Some(Discarded::Mismatch)));
    }
    let (remote_len, local_len) = match job.request.direction {
        Direction::Upload => (None, Some(found)),
        Direction::Download => (Some(found), None),
    };
    Ok(match stop.or(same(job, entry, remote, remote_len, local, local_len, found)).await?? {
        Some(true) => (found, None),
        Some(false) => (0, Some(Discarded::Mismatch)),
        None => (0, Some(Discarded::Unverifiable)),
    })
}

async fn verify(job: &Job, entry: &Entry, stop: &mut Stop, remote: &str, local: &Path, size: u64) -> Result<(), End> {
    (job.events)(TransferEvent::Verifying);
    match stop.or(same(job, entry, remote, None, local, Some(size), size)).await?? {
        Some(true) => Ok(()),
        Some(false) => Err(FileError::Mismatch.into()),
        None => Err(FileError::Unverified.into()),
    }
}

async fn same(
    job: &Job,
    entry: &Entry,
    remote: &str,
    remote_len: Option<u64>,
    path: &Path,
    local_len: Option<u64>,
    bytes: u64,
) -> Result<Option<bool>, FileError> {
    let Some(theirs) = checksum::remote(&job.manager, entry, job.request.id, remote, remote_len, bytes).await? else {
        return Ok(None);
    };
    let flag = Arc::new(AtomicBool::new(false));
    let _cancel = Cancel(flag.clone());
    let ours = checksum::local(path.to_owned(), local_len, flag).await.map_err(local)?;
    Ok(Some(ours == theirs))
}

fn baseline(meta: &std::fs::Metadata) -> io::Result<(u64, SystemTime)> {
    Ok((meta.len(), meta.modified()?))
}

async fn unchanged(path: &Path, base: (u64, SystemTime)) -> bool {
    tokio::fs::metadata(path).await.and_then(|meta| baseline(&meta)).is_ok_and(|now| now == base)
}

#[cfg(unix)]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    std::os::unix::fs::PermissionsExt::mode(&meta.permissions())
}

#[cfg(not(unix))]
fn mode_of(meta: &std::fs::Metadata) -> u32 {
    match meta.permissions().readonly() {
        true => 0o444,
        false => 0o644,
    }
}

#[cfg(unix)]
fn create_mode(options: &mut tokio::fs::OpenOptions, mode: u32) {
    options.mode(mode);
}

#[cfg(not(unix))]
fn create_mode(_: &mut tokio::fs::OpenOptions, _: u32) {}

#[cfg(unix)]
fn no_follow(options: &mut tokio::fs::OpenOptions) {
    options.custom_flags(libc::O_NOFOLLOW);
}

#[cfg(not(unix))]
fn no_follow(_: &mut tokio::fs::OpenOptions) {}

#[cfg(unix)]
fn set_mode(permissions: &mut std::fs::Permissions, mode: u32) {
    std::os::unix::fs::PermissionsExt::set_mode(permissions, mode);
}

#[cfg(not(unix))]
fn set_mode(permissions: &mut std::fs::Permissions, mode: u32) {
    permissions.set_readonly(mode & 0o200 == 0);
}

pub(super) fn local(error: io::Error) -> FileError {
    FileError::Local(error.kind())
}

pub(super) fn copy_error(error: CopyError) -> FileError {
    match error {
        CopyError::Remote(error) => FileError::Remote(error),
        CopyError::Local(error) => local(error),
        CopyError::Short => FileError::SourceChanged,
    }
}

#[cfg(all(test, unix))]
pub(super) mod tests;
