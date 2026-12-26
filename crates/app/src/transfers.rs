//! Interactive cmd expands paired percent signs even inside quotes. Reject expansions
//! across the entire drop because batch-file percent doubling does not apply at the prompt.
//! In-memory transfer queue. Admit rows under the model lock and pin every attempt to the
//! original route. Register work before dispatch. Release the lock before backend calls, `stop`
//! and `Files` updates. Settings reads nest inside the model lock, never the reverse.
//!
//! Queue callbacks in arrival order with fresh attempt IDs, even inside `start_transfer`.
//! Mark `Finished` before posting it so a racing removal can collect the part with `stop(true)`.
//! A pause can lose to publication. Honor the result even after signalling and keep the slot
//! until `Ended`, including after row removal. Count starts, signals and posts for `settle`,
//! but hold `Working` through cleanup for shutdown. Parts may outlive the shutdown deadline.
//!
//! Stop scheduling a folder on connection loss before its failing attempt ends. Normalize
//! local roots before checking for directory links so a trailing slash cannot hide a link.
//! A listing loses its slot as soon as its ticket is void. Recheck between requests since
//! in-flight work can still create directories. Merge only real directories, exclude part
//! names and fold download paths on macOS and Windows to avoid overwriting another tree entry.
//! Remote names are POSIX. Check for Windows separators, prefixes and aliases only when
//! deriving local destinations, never when addressing the remote file.
//!
//! Terminal sends recheck the shell and epoch before creating a private directory and before
//! calling `add`, which still awaits the host name. Restrict names to ASCII for non-UTF-8
//! shells so typed paths match SFTP names. Validate and escape paths before queueing and
//! return text only after all promised uploads succeed (see `state.rs`).
//!
//! shortcut: an upload paused while reconnecting after its rename request went out unanswered gets
//! no result from core, so the row shows `Paused` though the target may already be the new file;
//! resuming then meets `error-file-exists` and asks, losing no data. Tell the two apart once core can
//! report that case when stopped.
//!
//! shortcut: case is folded with to_lowercase whatever the volume, so on a case-sensitive volume the
//! second name is skipped although it could be written; compare with the volume's own rule when that
//! matters.
//!
//! shortcut: the directory is trusted once it reads back as a directory with mode 0700; its owner is
//! not read (Metadata has no uid) and it is not listed for entries planted before the mode was set,
//! which needs a server that ignores the mkdir mode and a umask that lets others write; check both
//! when such servers matter. It is not read again before a row that was paused, retried or queued
//! long after, so a directory the server cleaned up and another account re-made under the same name
//! would be written into; re-check it before each attempt when rows that outlive a server's /tmp
//! cleanup matter.
//!
//! shortcut: two names in one send that differ only in Unicode normalization can meet on a server that
//! folds them, and then the transfer_conflict setting decides; give these rows a fixed skip when that
//! matters.
//!
//! shortcut: a send that ends early leaves the completion records of its other rows until the app
//! quits; forget them when sends are frequent enough to matter.

mod edits;
mod list;
mod publication;
pub use publication::*;
mod row;
mod state;

use crate::app::{AppError, Core, ModelId, Tracked, Tracker, app_error, failed};
use crate::backend::{Backend, BackendError, FilesLink, LeftPart, TransferEvents};
use crate::errors::{error_text, file_error_text};
use crate::files::{Files, Place, Source, join, parent};
use crate::format;
use crate::hosts::ColumnDef;
use crate::i18n::{self, Arg, Text};
use crate::sessions::{SAMPLE, Working};
use crate::settings::{self, SortState};
use edits::{Edit, Reread};
use jiff::Timestamp;
use list::SORT;
use rokan_core::connections::{ConnectionError, ENCODINGS};
use rokan_core::ssh::{
    Direction, FileError, Kind, ManagerError, Route, SftpError, Shell, TransferEvent, TransferProgress, TransferRequest, shown_path, split_local,
    windows_target,
};
use rokan_core::vault::open::random_uuid;
use rokan_core::zone;
use row::{Fate, File, Listing, Row};
use serde::{Deserialize, Serialize};
use state::{Batch, State};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::atomic::{self, AtomicBool};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::select;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::sleep;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferDirection {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferState {
    Queued,
    Running,
    Verifying,
    Reconnecting,
    Failed,
    Done,
    Paused,
    Waiting,
    Preparing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferEnd {
    Done,
    Skipped,
    Failed { reason: String },
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ConflictPolicy {
    Ask,
    Overwrite,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ConflictChoice {
    Overwrite,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferConflict {
    pub id: String,
    pub transfer: String,
    pub name: String,
    pub target: String,
    pub existing: String,
    pub incoming: String,
    pub more: u32,
    pub others: bool,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferRow {
    pub id: String,
    pub name: String,
    pub folder: bool,
    pub direction: TransferDirection,
    pub connection: String,
    pub host: String,
    pub from: String,
    pub to: String,
    pub state: TransferState,
    pub tone: TransferTone,
    pub status: String,
    pub note: String,
    pub total: Option<u64>,
    pub moved: u64,
    pub rate: u64,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    pub done_at: String,
    pub size: String,
    pub percent: Option<u32>,
    pub speed: String,
    pub eta: String,
    pub rates: Vec<Option<u64>>,
    pub average: String,
    pub transferred: String,
    pub actions: Vec<TransferAction>,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub primary: Option<TransferAction>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferScope {
    #[default]
    All,
    Paused,
    Running,
    Queued,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferGroup {
    Running,
    Queued,
    Paused,
    Failed,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferAction {
    Resolve,
    Pause,
    Resume,
    Retry,
    Remove,
    Prioritize,
    Reveal,
    CopyRemotePath,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferFilter {
    pub query: String,
    pub scope: TransferScope,
    pub direction: Option<TransferDirection>,
    pub connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferHost {
    pub connection: String,
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferSection {
    pub group: TransferGroup,
    pub title: String,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TransferList {
    Page,
    Panel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferView {
    pub shown: Vec<u32>,
    pub sections: Vec<TransferSection>,
    pub sort: Option<SortState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransfersSnapshot {
    pub revision: u64,
    pub rows: Vec<TransferRow>,
    pub page: TransferView,
    pub panel: TransferView,
    pub parallel: u32,
    pub rate: u32,
    pub unfinished: u32,
    pub total: u32,
    pub running: u32,
    pub queued: u32,
    pub failed: u32,
    pub done: u32,
    pub uploads: u32,
    pub downloads: u32,
    pub hosts: Vec<TransferHost>,
    pub filter: TransferFilter,
    pub percent: Option<u32>,
    pub download_speed: String,
    pub upload_speed: String,
    pub speed: String,
    pub remaining: String,
    pub paused: u32,
    pub conflict: ConflictPolicy,
    pub conflicts: Vec<TransferConflict>,
    pub columns: Vec<ColumnDef>,
    pub summary: String,
    pub pausable: u32,
    pub alerts: Vec<TransferAlert>,
    pub batch: Option<TransferBatch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferAlert {
    pub id: String,
    pub serial: u64,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferBatch {
    pub serial: u64,
    pub completed: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferIssue {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TransferDetail {
    pub files: u32,
    pub finished: u32,
    pub verified: bool,
    pub skipped: Vec<String>,
    pub failures: Vec<TransferIssue>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Transfers {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    files: Arc<Files>,
    poster: Poster,
    state: Mutex<State>,
    wake: Notify,
    checking: tokio::sync::Mutex<()>,
    watching: AtomicBool,
}

#[derive(Clone)]
struct Poster {
    queue: mpsc::UnboundedSender<Post>,
    tracker: Tracker,
}

struct Post {
    attempt: u64,
    msg: Msg,
    _tracked: Tracked,
}

enum Msg {
    Event(TransferEvent),
    Progress(TransferProgress),
    Ended(TransferProgress, Option<Box<dyn LeftPart>>, Working),
}

struct Attempt {
    row: u64,
    file: usize,
    signal: Option<oneshot::Sender<(bool, Tracked)>>,
    finished: Option<Result<(), FileError>>,
}

pub struct StagedImage(PathBuf);

impl StagedImage {
    pub fn create() -> std::io::Result<Self> {
        let uuid = random_uuid().map_err(std::io::Error::other)?;
        let dir = std::env::temp_dir().join(format!("rokan-paste-{uuid}"));
        std::fs::create_dir(&dir)?;
        Ok(Self(dir.join("pasted-image.png")))
    }
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagedImage {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(self.0.parent().unwrap());
    }
}

struct Item {
    image: Option<StagedImage>,
    name: String,
    folder: bool,
    local: PathBuf,
    remote: String,
    size: Option<u64>,
    from: String,
    to: String,
    promised: bool,
    edit: Option<u64>,
}

struct Launch {
    number: u64,
    request: TransferRequest,
    signal: oneshot::Receiver<(bool, Tracked)>,
    working: Working,
    tracked: Tracked,
}

struct Fetch {
    conflict: u64,
    connection: Uuid,
    route: Route,
    direction: Direction,
    local: PathBuf,
    remote: String,
    _working: Working,
}

enum Halt {
    Void,
    Error(Text),
}

struct List {
    ticket: u64,
    row: u64,
    connection: Uuid,
    route: Route,
    direction: Direction,
    local: PathBuf,
    remote: String,
    _working: Working,
}

#[derive(Default)]
struct Effects {
    activity_changed: bool,
    launches: Vec<Launch>,
    discards: Vec<(Box<dyn LeftPart>, Working)>,
    fetches: Vec<Fetch>,
    lists: Vec<List>,
    changed: Vec<(Uuid, String)>,
    rereads: Vec<Reread>,
}

const ATTEMPT: u64 = 0x7a5f_e400_0000_0000;
const PART: &str = ".rokan-part";
const LISTED: usize = 100;

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Transfers {
    pub fn prioritize(&self, id: String) {
        {
            let mut state = self.inner.lock();
            let Some(at) = state.position(&id).filter(|at| *at > 0) else { return };
            state.rows[..=at].rotate_right(1);
            state.revision += 1;
        }
        self.inner.notify();
    }

    pub fn clear_finished(&self) {
        let fx = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            let done = state.rows.extract_if(.., |row| row.state() == TransferState::Done).collect();
            self.inner.close(state, done)
        };
        self.inner.apply(fx);
    }

    pub fn pause(&self, id: String) {
        let id = id.parse().ok();
        self.inner.pause(|row| Some(row.id) == id);
    }

    pub fn resume(&self, id: String) {
        let id = id.parse().ok();
        self.inner.resume(|row| Some(row.id) == id);
    }

    pub fn pause_all(&self) {
        self.inner.pause(|_| true);
    }

    pub fn resume_all(&self) {
        self.inner.resume(|row| row.paused);
    }

    pub fn set_filter(&self, filter: TransferFilter) {
        {
            let mut state = self.inner.lock();
            let old = std::mem::replace(&mut state.filter, filter);
            state.keep_filter();
            if state.filter == old {
                return;
            }
        }
        self.inner.core.notify_only(ModelId::Transfers);
    }

    pub fn local_path(&self, id: String) -> String {
        let state = self.inner.lock();
        state.get(&id).map_or_else(String::new, |row| row.local.to_string_lossy().into_owned())
    }

    pub fn remote_path(&self, id: String) -> String {
        let state = self.inner.lock();
        state.get(&id).map_or_else(String::new, |row| row.remote.clone())
    }

    pub fn detail(&self, id: String) -> Option<TransferDetail> {
        let lang = i18n::current();
        let state = self.inner.lock();
        state.detail(&id, &lang)
    }

    pub async fn upload(&self, session: String, dir: String, visit: u64, local: Vec<String>, into: Option<String>) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.upload(session, dir, visit, local, into).await }).await
    }

    pub async fn download(&self, session: String, dir: String, visit: u64, rows: Vec<String>, local_dir: String) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move { inner.download(session, dir, visit, rows, local_dir).await })
            .await
    }

    pub async fn download_to(&self, session: String, dir: String, visit: u64, row: String, local: String) -> Result<String, AppError> {
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move { inner.download_to(session, dir, visit, row, local).await })
            .await
    }

    pub async fn settled(&self, id: String) -> TransferEnd {
        let id = id.parse().ok();
        loop {
            let mut woken = pin!(self.inner.wake.notified());
            woken.as_mut().enable();
            if let Some(end) = self.inner.settled(id) {
                return end;
            }
            woken.await;
        }
    }

    pub async fn send(&self, session: String, epoch: u64, local: Vec<String>) -> Result<String, AppError> {
        self.send_owned(session, epoch, local, None).await
    }

    pub async fn edit(&self, session: String, dir: String, visit: u64, row: String) -> Result<String, AppError> {
        let inner = self.inner.clone();
        let (id, edit) = self.inner.core.exec(async move { inner.copy(session, dir, visit, row).await }).await?;
        match self.settled(id.to_string()).await {
            TransferEnd::Done => {}
            TransferEnd::Failed { reason } => {
                self.remove(id.to_string());
                return Err(AppError::Failed { message: reason });
            }
            TransferEnd::Skipped | TransferEnd::Removed => return Err(refused("transfer-edit-stopped")),
        }
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.register(edit).await }).await
    }

    pub async fn check_edits(&self) {
        self.inner.check_edits().await;
    }

    pub fn watch_edits(&self) {
        self.inner.watch();
    }

    pub fn retry(&self, id: String) -> Result<(), AppError> {
        let fx = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            let at = state.position(&id).ok_or_else(|| refused("transfer-not-found"))?;
            if state.rows[at].error().is_none() {
                return Ok(());
            }
            state.edit(&self.inner.core, at, |row| {
                row.recorded = false;
                row.stopped = None;
                if let Listing::Failed(_) = row.listing {
                    row.listing = Listing::Pending;
                }
                for file in row.files.iter_mut().filter(|file| file.error().is_some()) {
                    file.fate = Fate::Queued;
                }
            });
            self.inner.schedule(state)
        };
        self.inner.apply(fx);
        Ok(())
    }

    pub fn remove(&self, id: String) {
        let fx = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            let Some(at) = state.position(&id) else { return };
            let row = state.rows.remove(at);
            self.inner.close(state, vec![row])
        };
        self.inner.apply(fx);
    }

    pub async fn set_parallel(&self, files: u32) -> Result<(), AppError> {
        let written = self.inner.core.settings.set_transfer_parallel(files)?;
        let fx = self.inner.schedule(&mut self.inner.lock());
        self.inner.apply(fx);
        settings::wait(written).await
    }

    pub async fn set_rate(&self, megabytes: u32) -> Result<(), AppError> {
        let written = self.inner.core.settings.set_transfer_rate(megabytes)?;
        self.inner.notify();
        settings::wait(written).await
    }

    pub async fn set_sort(&self, list: TransferList, column: Option<String>, ascending: bool) -> Result<(), AppError> {
        let (changed, written) = SORT.set(&self.inner.core, list.table(), column, ascending, None)?;
        if changed {
            self.inner.core.notify_only(ModelId::Transfers);
        }
        settings::wait(written).await
    }

    pub async fn set_conflict(&self, policy: ConflictPolicy) -> Result<(), AppError> {
        let written = self.inner.core.settings.set_transfer_conflict(policy)?;
        self.inner.notify();
        settings::wait(written).await
    }

    pub fn resolve(&self, conflict: String, choice: ConflictChoice, rest: bool) -> Result<(), AppError> {
        let fx = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            let (at, index) = state
                .pending()
                .filter(|id| *id == conflict)
                .and_then(|id| state.conflict(id.parse().ok()?))
                .ok_or_else(|| refused("transfer-not-found"))?;
            state.edit(&self.inner.core, at, |row| {
                let rest = rest && row.offers_rest();
                for (i, file) in row.files.iter_mut().enumerate() {
                    if i == index || rest && file.unanswered() {
                        file.answer(choice);
                    }
                }
                row.paused &= row.unsettled();
            });
            self.inner.schedule(state)
        };
        self.inner.apply(fx);
        Ok(())
    }
}

impl Transfers {
    pub async fn send_image(&self, session: String, epoch: u64, image: StagedImage) -> Result<String, AppError> {
        let local = image.as_path().to_str().ok_or_else(|| refused("error-file-invalid"))?.to_owned();
        self.send_owned(session, epoch, vec![local], Some(image)).await
    }

    async fn send_owned(&self, session: String, epoch: u64, local: Vec<String>, image: Option<StagedImage>) -> Result<String, AppError> {
        let inner = self.inner.clone();
        let (text, mut rows) = self.inner.core.exec(async move { inner.send(session, epoch, local, image).await }).await?;
        loop {
            let mut woken = pin!(self.inner.wake.notified());
            woken.as_mut().enable();
            let mut waiting = Vec::new();
            for id in rows {
                match self.inner.settled(Some(id)) {
                    None => waiting.push(id),
                    Some(TransferEnd::Done) => {}
                    Some(TransferEnd::Failed { reason }) => return Err(AppError::Failed { message: reason }),
                    Some(TransferEnd::Skipped | TransferEnd::Removed) => return Err(refused("transfer-send-stopped")),
                }
            }
            if waiting.is_empty() {
                return Ok(text);
            }
            rows = waiting;
            woken.await;
        }
    }

    pub fn state(&self) -> TransfersSnapshot {
        self.snapshot(&i18n::current())
    }

    pub(crate) fn new(core: Arc<Core>, files: Arc<Files>) -> Arc<Transfers> {
        let (queue, mut received) = mpsc::unbounded_channel::<Post>();
        let inner = Arc::new(Inner {
            poster: Poster {
                queue,
                tracker: core.in_flight.clone(),
            },
            core,
            files,
            state: Mutex::default(),
            wake: Notify::new(),
            checking: tokio::sync::Mutex::default(),
            watching: AtomicBool::new(false),
        });
        let handler = Arc::downgrade(&inner);
        inner.core.runtime.spawn(async move {
            while let Some(post) = received.recv().await {
                let Some(inner) = handler.upgrade() else { break };
                inner.handle(post);
            }
        });
        Arc::new(Transfers { inner })
    }

    pub(crate) fn close_all(&self) {
        let (sent, fx) = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            let sent = std::mem::take(&mut state.edits).into_iter().filter(Edit::sent).collect();
            state.batch = Batch::default();
            let rows = std::mem::take(&mut state.rows);
            (sent, self.inner.close(state, rows))
        };
        self.inner.apply(fx);
        self.inner.clean(sent);
    }

    pub(crate) fn running(&self, connection: Uuid) -> bool {
        let running = |row: &Row| row.connection == connection && row.state() == TransferState::Running;
        self.inner.lock().rows.iter().any(running)
    }

    pub(crate) fn uploading(&self, connection: Uuid, path: &str) -> bool {
        self.inner.lock().rows.iter().any(|row| {
            row.direction == Direction::Upload
                && row.connection == connection
                && row.remote == path
                && !matches!(row.state(), TransferState::Done | TransferState::Failed)
        })
    }
}

impl Poster {
    fn post(&self, attempt: u64, msg: Msg) {
        let _ = self.queue.send(Post {
            attempt,
            msg,
            _tracked: self.tracker.track(),
        });
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn notify(&self) {
        self.core.notify(ModelId::Transfers);
        self.wake.notify_waiters();
    }

    fn settled(&self, id: Option<u64>) -> Option<TransferEnd> {
        let lang = i18n::current();
        let mut state = self.lock();
        match id.and_then(|id| state.find(id)) {
            Some(at) => state.rows[at].outcome(&lang),
            None => Some(id.and_then(|id| state.ended.remove(&id)).unwrap_or(TransferEnd::Removed)),
        }
    }

    async fn upload(self: &Arc<Self>, session: String, dir: String, visit: u64, local: Vec<String>, into: Option<String>) -> Result<(), AppError> {
        let place = self.files.place(&session, &dir, visit, into.as_deref())?;
        let mut items = Vec::new();
        for local in local {
            let item = self.local_item(local).await?;
            items.push(Item {
                remote: join(&place.dir, &item.name),
                to: folder(&place.dir, '/'),
                ..item
            });
        }
        self.add_used(place, Direction::Upload, items).await.map(drop)
    }

    async fn send(self: &Arc<Self>, session: String, epoch: u64, local: Vec<String>, mut image: Option<StagedImage>) -> Result<(String, Vec<u64>), AppError> {
        if local.is_empty() {
            return Err(refused("error-file-invalid"));
        }
        let (connection, shell) = self.shell(&session, epoch)?;
        let unchanged = || match self.shell(&session, epoch)? {
            (_, now) if now == shell => Ok(()),
            _ => Err(refused("transfer-send-route-changed")),
        };
        let (route, utf8) = (shell.route.clone(), shell.encoding == ENCODINGS[0]);
        let mut items = Vec::new();
        for local in local {
            let mut item = self.local_item(local).await?;
            item.image = image.take();
            items.push(item);
        }
        let link = match self.core.backend.open_files(connection, false, Some(route.clone())).await {
            Err(e) if route_changed(&e) => return Err(refused("transfer-send-route-changed")),
            opened => opened.map_err(|e| failed(&e))?,
        };
        unchanged()?;
        let dir = private_dir(&*link).await.ok_or_else(|| refused("transfer-send-no-dir"))?;
        let mut taken = HashSet::new();
        let items: Vec<Item> = items
            .into_iter()
            .map(|item| {
                let name = unique(sendable(&item.name, utf8), &mut taken);
                Item {
                    remote: join(&dir, &name),
                    to: folder(&dir, '/'),
                    promised: true,
                    name,
                    ..item
                }
            })
            .collect();
        let paths = items.iter().map(|item| item.remote.clone()).collect();
        let text = if link.windows() { typed_windows_paths(paths) } else { typed_paths(paths) }?;
        unchanged()?;
        let place = Place { connection, route, dir };
        Ok((text, self.add(place, Direction::Upload, items).await?))
    }

    fn shell(&self, session: &str, epoch: u64) -> Result<(Uuid, Shell), AppError> {
        let remote = self.files.remote(session).ok_or_else(|| refused("files-no-session"))?;
        match remote.shell.filter(|_| remote.connected && remote.epoch == epoch) {
            Some(shell) => Ok((remote.connection, shell)),
            None => Err(refused("transfer-send-disconnected")),
        }
    }

    async fn local_item(&self, local: String) -> Result<Item, AppError> {
        let local: PathBuf = Path::new(&local).components().collect();
        if !local.is_absolute() {
            return Err(refused("error-file-invalid"));
        }
        let entry = self.core.backend.local_entry(local.clone()).await.map_err(|e| failed(&e))?;
        let name = local
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| refused("error-file-invalid"))?
            .to_owned();
        let directory = match entry.kind {
            Kind::File => false,
            Kind::Dir if entry.link => return Err(app_error(&Text::new("transfer-folder-link").arg("name", Arg::Str(name)))),
            Kind::Dir => true,
            _ => return Err(refused("error-file-not-a-file")),
        };
        Ok(Item {
            size: (!directory).then_some(entry.size),
            folder: directory,
            from: shown(&local.with_file_name(""), &self.core.backend.home(), std::path::MAIN_SEPARATOR),
            remote: String::new(),
            to: String::new(),
            name,
            local,
            image: None,
            promised: false,
            edit: None,
        })
    }

    async fn download(self: &Arc<Self>, session: String, dir: String, visit: u64, rows: Vec<String>, local_dir: String) -> Result<(), AppError> {
        let local_dir = PathBuf::from(local_dir);
        if !local_dir.is_absolute() {
            return Err(refused("error-file-invalid"));
        }
        let (place, sources) = self.files.sources(&session, &dir, visit, &rows).await?;
        let (from, to) = (folder(&place.dir, '/'), shown(&local_dir, &self.core.backend.home(), std::path::MAIN_SEPARATOR));
        let mut items = Vec::new();
        for source in sources {
            if !download_relative(&source.name, cfg!(windows)) {
                return Err(refused("error-file-invalid"));
            }
            items.push(Item {
                folder: source.folder,
                local: local_dir.join(&source.name),
                remote: source.path,
                size: source.size,
                from: from.clone(),
                to: to.clone(),
                name: source.name,
                image: None,
                promised: false,
                edit: None,
            });
        }
        self.add_used(place, Direction::Download, items).await.map(drop)
    }

    async fn download_to(self: &Arc<Self>, session: String, dir: String, visit: u64, row: String, local: String) -> Result<String, AppError> {
        let local = PathBuf::from(local);
        let to = match split_local(&local) {
            Some((parent, name)) if name.to_str().is_some() => shown(parent, &self.core.backend.home(), std::path::MAIN_SEPARATOR),
            _ => return Err(refused("error-file-invalid")),
        };
        let (place, sources) = self.files.sources(&session, &dir, visit, &[row]).await?;
        Ok(self.promise(place, sources, local, to).await?.to_string())
    }

    async fn promise(self: &Arc<Self>, place: Place, sources: Vec<Source>, local: PathBuf, to: String) -> Result<u64, AppError> {
        let from = folder(&place.dir, '/');
        let items = sources
            .into_iter()
            .map(|source| Item {
                folder: source.folder,
                local: local.clone(),
                remote: source.path,
                size: source.size,
                from: from.clone(),
                to: to.clone(),
                name: source.name,
                image: None,
                promised: true,
                edit: None,
            })
            .collect();
        Ok(self.add_used(place, Direction::Download, items).await?[0])
    }

    async fn add_used(self: &Arc<Self>, place: Place, direction: Direction, items: Vec<Item>) -> Result<Vec<u64>, AppError> {
        let (connection, used) = (place.connection, items.iter().map(|item| (item.folder, item.remote.clone())).collect());
        let added = self.add(place, direction, items).await?;
        self.files.used(connection, used);
        Ok(added)
    }

    async fn add(self: &Arc<Self>, place: Place, direction: Direction, items: Vec<Item>) -> Result<Vec<u64>, AppError> {
        let host = self.host(place.connection).await;
        let (added, fx) = {
            let mut guard = self.lock();
            let state = &mut *guard;
            let added = self.push(state, place.connection, &place.route, &host, direction, items)?;
            (added, self.schedule(state))
        };
        self.apply(fx);
        Ok(added)
    }

    async fn host(&self, connection: Uuid) -> String {
        match self.core.backend.connection(connection).await {
            Ok(Some(profile)) => profile.name,
            _ => connection.to_string(),
        }
    }

    fn push(&self, state: &mut State, connection: Uuid, route: &Route, host: &str, direction: Direction, items: Vec<Item>) -> Result<Vec<u64>, AppError> {
        self.core.admit()?;
        let mut added = Vec::new();
        for item in items {
            state.serial += 1;
            added.push(state.serial);
            let (files, listing) = match item.folder {
                true => (Vec::new(), Listing::Pending),
                false => (
                    vec![File::new(item.name.clone(), item.local.clone(), item.remote.clone(), item.size)],
                    Listing::Listed,
                ),
            };
            state.rows.push(Row {
                recorded: false,
                id: state.serial,
                name: item.name,
                folder: item.folder,
                local: item.local,
                remote: item.remote,
                listing,
                skipped: Vec::new(),
                direction,
                connection,
                host: host.to_owned(),
                route: route.clone(),
                from: item.from,
                to: item.to,
                files,
                started: None,
                finished: None,
                entered: 0,
                rates: VecDeque::new(),
                paused: false,
                stopped: None,
                image: item.image,
                promised: item.promised,
                edit: item.edit,
            });
        }
        state.revision += 1;
        Ok(added)
    }

    fn schedule(&self, state: &mut State) -> Effects {
        let (parallel, policy) = (self.core.settings.transfer_parallel() as usize, self.core.settings.transfer_conflict());
        let (mut launches, mut lists) = (Vec::new(), Vec::new());
        while state.slots() < parallel
            && let Some((at, index)) = state.next()
        {
            state.serial += 1;
            let number = state.serial;
            let Some(index) = index else {
                state.edit(&self.core, at, |row| {
                    row.started.get_or_insert_with(|| Timestamp::now().as_second());
                    row.listing = Listing::Running(number);
                });
                let row = &state.rows[at];
                lists.push(List {
                    ticket: number,
                    row: row.id,
                    connection: row.connection,
                    route: row.route.clone(),
                    direction: row.direction,
                    local: row.local.clone(),
                    remote: row.remote.clone(),
                    _working: self.core.busy.start(),
                });
                continue;
            };
            let (signal, receiver) = oneshot::channel();
            let attempt = Attempt {
                row: state.rows[at].id,
                file: index,
                signal: Some(signal),
                finished: None,
            };
            state.attempts.insert(number, attempt);
            let (overwrite, expect) = state.terms(at, index, policy);
            let request = state.edit(&self.core, at, |row| {
                row.started.get_or_insert_with(|| Timestamp::now().as_second());
                let file = &mut row.files[index];
                file.fate = Fate::Running(number, TransferState::Running);
                TransferRequest {
                    id: Uuid::from_u64_pair(ATTEMPT, number),
                    connection: row.connection,
                    direction: row.direction,
                    local: file.local.clone(),
                    remote: file.remote.clone(),
                    overwrite,
                    route: Some(row.route.clone()),
                    expect,
                }
            });
            launches.push(Launch {
                number,
                request,
                signal: receiver,
                working: self.core.busy.start(),
                tracked: self.core.in_flight.track(),
            });
        }
        state.conclude();
        Effects {
            activity_changed: std::mem::take(&mut state.activity_changed),
            launches,
            lists,
            ..Effects::default()
        }
    }

    fn close(&self, state: &mut State, rows: Vec<Row>) -> Effects {
        if !rows.is_empty() {
            state.revision += 1;
        }
        state.keep_filter();
        let (lang, mut discards) = (i18n::current(), Vec::new());
        for row in rows {
            if state.batch.rows.remove(&row.id) {
                state.batch.count(&row);
            }
            if row.promised {
                state.ended.insert(row.id, row.outcome(&lang).unwrap_or(TransferEnd::Removed));
            }
            self.signal(&mut state.attempts, &row.files, false);
            discards.extend(row.files.into_iter().filter_map(|file| file.left).map(|left| (left, self.core.busy.start())));
        }
        Effects {
            discards,
            ..self.schedule(state)
        }
    }

    fn pause(self: &Arc<Self>, chosen: impl Fn(&Row) -> bool) {
        let fx = {
            let mut guard = self.lock();
            let state = &mut *guard;
            for at in 0..state.rows.len() {
                if chosen(&state.rows[at]) && state.rows[at].pausable() {
                    self.hold(state, at);
                }
            }
            self.schedule(state)
        };
        self.apply(fx);
    }

    fn hold(&self, state: &mut State, at: usize) {
        state.edit(&self.core, at, |row| {
            row.paused = true;
            if let Listing::Running(_) = row.listing {
                row.listing = Listing::Pending;
            }
        });
        self.signal(&mut state.attempts, &state.rows[at].files, true);
    }

    fn resume(self: &Arc<Self>, chosen: impl Fn(&Row) -> bool) {
        let fx = {
            let mut guard = self.lock();
            let state = &mut *guard;
            for at in 0..state.rows.len() {
                if chosen(&state.rows[at]) {
                    state.edit(&self.core, at, |row| row.paused = false);
                }
            }
            self.schedule(state)
        };
        self.apply(fx);
    }

    fn signal(&self, attempts: &mut HashMap<u64, Attempt>, files: &[File], keep: bool) {
        for file in files {
            if let Fate::Running(number, _) = file.fate
                && let Some(signal) = attempts.get_mut(&number).and_then(|attempt| attempt.signal.take())
            {
                let _ = signal.send((keep, self.core.in_flight.track()));
            }
        }
    }

    fn handle(self: &Arc<Self>, post: Post) {
        let home = self.core.backend.home();
        let fx = {
            let mut guard = self.lock();
            let state = &mut *guard;
            match post.msg {
                Msg::Event(TransferEvent::Finished(result)) => {
                    let Some(attempt) = state.attempts.get_mut(&post.attempt) else { return };
                    let lost = match &result {
                        Err(e @ (FileError::Connection(_) | FileError::Remote(SftpError::Closed | SftpError::Timeout))) => Some(file_error_text(e)),
                        _ => None,
                    };
                    attempt.finished = Some(result);
                    if let Some(signal) = attempt.signal.take() {
                        let _ = signal.send((true, self.core.in_flight.track()));
                    }
                    let row = attempt.row;
                    if let Some(text) = lost
                        && let Some(at) = state.find(row)
                        && state.rows[at].folder
                    {
                        state.rows[at].stopped.get_or_insert(text);
                        self.signal(&mut state.attempts, &state.rows[at].files, true);
                    }
                    return;
                }
                Msg::Event(event) => {
                    let Some((at, index)) = state.locate(post.attempt) else { return };
                    if state.attempts[&post.attempt].signal.is_none() {
                        return;
                    }
                    state.edit(&self.core, at, |row| row.files[index].apply(event));
                    Effects::default()
                }
                Msg::Progress(progress) => {
                    let Some((at, index)) = state.locate(post.attempt) else { return };
                    let row = &mut state.rows[at];
                    let before = (row.files[index].amount, row.files[index].rate());
                    row.files[index].sample(progress.moved);
                    let drawn = row.record(index);
                    if (row.files[index].amount, row.files[index].rate()) == before && !drawn {
                        return;
                    }
                    Effects::default()
                }
                Msg::Ended(progress, left, _working) => {
                    let attempt = state.attempts.remove(&post.attempt);
                    let (mut fetches, mut changed, mut rereads) = (Vec::new(), Vec::new(), Vec::new());
                    let gone = match attempt.and_then(|attempt| Some((state.find(attempt.row)?, attempt))) {
                        Some((at, attempt)) => {
                            state.serial += 1;
                            let (id, policy) = (state.serial, self.core.settings.transfer_conflict());
                            state.edit(&self.core, at, |row| {
                                if row.edit.is_some() {
                                    row.files[attempt.file].answer = None;
                                }
                                let met = row.met(attempt.file, policy, id, &home);
                                row.files[attempt.file].end(progress.moved, attempt.finished, left, met);
                                row.paused &= row.unsettled();
                            });
                            rereads.extend(self.reread(state, at, attempt.file));
                            let (row, file) = (&state.rows[at], &state.rows[at].files[attempt.file]);
                            if row.direction == Direction::Upload && matches!(file.fate, Fate::Done) {
                                changed.extend(parent(&file.remote).map(|dir| (row.connection, dir)));
                            }
                            if file.conflict().is_some() {
                                fetches.push(Fetch {
                                    conflict: id,
                                    connection: row.connection,
                                    route: row.route.clone(),
                                    direction: row.direction,
                                    local: file.local.clone(),
                                    remote: file.remote.clone(),
                                    _working: self.core.busy.start(),
                                });
                            }
                            None
                        }
                        None => left,
                    };
                    let mut fx = self.schedule(state);
                    fx.discards.extend(gone.map(|left| (left, self.core.busy.start())));
                    fx.fetches = fetches;
                    fx.changed = changed;
                    fx.rereads = rereads;
                    fx
                }
            }
        };
        self.apply(fx);
    }

    async fn list(self: &Arc<Self>, list: List) {
        let listed = self.expand(&list).await;
        let uploaded = list.direction == Direction::Upload && listed.is_ok();
        let fx = {
            let mut guard = self.lock();
            let state = &mut *guard;
            let Some(at) = state.listing(&list) else { return };
            state.edit(&self.core, at, |row| match listed {
                Ok((files, skipped)) => (row.files, row.skipped, row.listing) = (files, skipped, Listing::Listed),
                Err(Halt::Error(text)) => row.listing = Listing::Failed(text),
                Err(Halt::Void) => {}
            });
            let mut fx = self.schedule(state);
            if uploaded {
                fx.changed.extend(parent(&list.remote).map(|dir| (list.connection, dir)));
            }
            fx
        };
        self.apply(fx);
    }

    async fn expand(&self, list: &List) -> Result<(Vec<File>, Vec<String>), Halt> {
        let backend = &self.core.backend;
        let text = |e: BackendError| Halt::Error(error_text(&e));
        let tree = match list.direction {
            Direction::Upload => {
                let tree = backend.local_tree(list.local.clone()).await.map_err(text)?;
                self.live(list)?;
                let link = self.open(list).await?;
                let mut inside = tree.entries.iter().map(|entry| join(&list.remote, &entry.path));
                if link.windows() && !(windows_target(&list.remote) && inside.all(|path| windows_target(&path))) {
                    return Err(Halt::Error(file_error_text(&FileError::Invalid("remote"))));
                }
                let dirs = tree.entries.iter().filter(|entry| entry.kind == Kind::Dir);
                for dir in std::iter::once(list.remote.clone()).chain(dirs.map(|entry| join(&list.remote, &entry.path))) {
                    self.live(list)?;
                    if let Err(e) = link.make_dir(dir.clone()).await {
                        self.live(list)?;
                        match link.lstat(dir).await {
                            Ok(meta) if meta.kind == Kind::Dir => {}
                            Ok(_) => return Err(Halt::Error(file_error_text(&FileError::Exists))),
                            Err(_) => return Err(text(e)),
                        }
                    }
                }
                tree
            }
            Direction::Download => {
                let link = self.open(list).await?;
                self.live(list)?;
                let mut tree = link.tree(list.remote.clone()).await.map_err(text)?;
                tree.entries.retain_mut(|entry| {
                    if download_relative(&entry.path, cfg!(windows)) {
                        return true;
                    }
                    tree.skipped.push(std::mem::take(&mut entry.path));
                    false
                });
                let dirs = tree.entries.iter().filter(|entry| entry.kind == Kind::Dir);
                for dir in std::iter::once(list.local.clone()).chain(dirs.map(|entry| list.local.join(&entry.path))) {
                    self.live(list)?;
                    backend.make_local_dir(dir).await.map_err(text)?;
                }
                tree
            }
        };
        let (mut files, mut skipped, mut folded) = (Vec::new(), tree.skipped, HashSet::new());
        let fold = list.direction == Direction::Download && cfg!(any(target_os = "macos", windows));
        for entry in tree.entries.into_iter().filter(|entry| entry.kind == Kind::File) {
            let name = entry.path.rsplit_once('/').map_or(&*entry.path, |(_, name)| name).as_bytes();
            let part = name.len() >= PART.len() && name[name.len() - PART.len()..].eq_ignore_ascii_case(PART.as_bytes());
            if part || (fold && !folded.insert(entry.path.to_lowercase())) {
                skipped.push(entry.path);
                continue;
            }
            files.push(File::new(
                entry.path.clone(),
                list.local.join(&entry.path),
                join(&list.remote, &entry.path),
                Some(entry.size),
            ));
        }
        Ok((files, skipped))
    }

    async fn open(&self, list: &List) -> Result<Arc<dyn FilesLink>, Halt> {
        match self.core.backend.open_files(list.connection, true, Some(list.route.clone())).await {
            Err(e) if route_changed(&e) => Err(Halt::Error(Text::new("files-route-changed"))),
            opened => opened.map_err(|e| Halt::Error(error_text(&e))),
        }
    }

    fn live(&self, list: &List) -> Result<(), Halt> {
        self.lock().listing(list).map(|_| ()).ok_or(Halt::Void)
    }

    async fn fetch(&self, fetch: Fetch) {
        let backend = &self.core.backend;
        let remote = async {
            let link = backend.open_files(fetch.connection, false, Some(fetch.route.clone())).await.ok()?;
            let meta = link.stat(fetch.remote.clone()).await.ok()?;
            Some(side(meta.size?, meta.modified))
        }
        .await;
        let local = backend
            .local_entry(fetch.local.clone())
            .await
            .ok()
            .map(|entry| side(entry.size, entry.modified));
        let (existing, incoming) = match fetch.direction {
            Direction::Upload => (remote, local),
            Direction::Download => (local, remote),
        };
        {
            let mut state = self.lock();
            let Some((at, index)) = state.conflict(fetch.conflict) else { return };
            if let Fate::Waiting(conflict) = &mut state.rows[at].files[index].fate {
                (conflict.existing, conflict.incoming) = (existing.unwrap_or_default(), incoming.unwrap_or_default());
            }
        }
        self.notify();
    }

    fn apply(self: &Arc<Self>, fx: Effects) {
        if fx.activity_changed {
            self.core.notify(ModelId::Activity);
        }
        for list in fx.lists {
            let inner = self.clone();
            drop(self.core.spawn(async move { inner.list(list).await }));
        }
        for fetch in fx.fetches {
            let inner = self.clone();
            drop(self.core.spawn(async move { inner.fetch(fetch).await }));
        }
        for reread in fx.rereads {
            let inner = self.clone();
            drop(self.core.spawn(async move { inner.rebase(reread).await }));
        }
        for launch in fx.launches {
            self.core.runtime.spawn(attempt(self.core.backend.clone(), self.poster.clone(), launch));
        }
        for (left, working) in fx.discards {
            drop(self.core.spawn(async move {
                left.discard().await;
                drop(working);
            }));
        }
        for (connection, dir) in fx.changed {
            self.files.changed(connection, &dir);
        }
        self.notify();
    }
}

async fn attempt(backend: Arc<dyn Backend>, poster: Poster, launch: Launch) {
    let Launch {
        number,
        request,
        mut signal,
        working,
        tracked,
    } = launch;
    let (events, finished) = (poster.clone(), Arc::new(AtomicBool::new(false)));
    let marked = finished.clone();
    let events: TransferEvents = Box::new(move |event| {
        if matches!(event, TransferEvent::Finished(_)) {
            marked.store(true, atomic::Ordering::SeqCst);
        }
        events.post(number, Msg::Event(event));
    });
    let link = backend.start_transfer(request, true, events);
    drop(tracked);
    let (keep, _tracked) = loop {
        select! {
            got = &mut signal => break got.map_or((false, None), |(keep, tracked)| (keep, Some(tracked))),
            () = sleep(SAMPLE) => poster.post(number, Msg::Progress(link.progress())),
        }
    };
    let progress = link.progress();
    let left = link.stop(keep || finished.load(atomic::Ordering::SeqCst)).await;
    poster.post(number, Msg::Ended(progress, left, working));
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn typed_paths(paths: Vec<String>) -> Result<String, AppError> {
    let mut typed = String::new();
    for path in paths {
        if !path.starts_with('/') || path.chars().any(char::is_control) {
            return Err(refused("error-file-invalid"));
        }
        for c in path.chars() {
            if c.is_ascii() && !c.is_ascii_alphanumeric() && !"/._-+:@%,=".contains(c) {
                typed.push('\\');
            }
            typed.push(c);
        }
        typed.push(' ');
    }
    Ok(typed)
}

fn typed_windows_paths(paths: Vec<String>) -> Result<String, AppError> {
    let mut typed = String::new();
    for path in paths {
        if path.contains(['"', '%', '$', '`']) || path.chars().any(char::is_control) {
            return Err(refused("error-file-invalid"));
        }
        typed.push_str(&format!("\"{}\" ", shown_path(&path)));
    }
    Ok(typed)
}

pub fn typed_local_paths(mut paths: Vec<String>, shell: crate::settings::LocalShell) -> Result<String, AppError> {
    use crate::settings::LocalShell::*;
    let mut typed = String::new();
    for path in &mut paths {
        let drive = matches!(path.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]);
        let unc = path
            .strip_prefix(r"\\")
            .and_then(|p| p.split_once('\\'))
            .is_some_and(|(server, rest)| !server.is_empty() && !rest.is_empty());
        if (!drive && !unc) || path.contains('"') || path.chars().any(char::is_control) {
            return Err(refused("error-file-invalid"));
        }
        match shell {
            Auto | PowerShell => typed.push_str(&format!("'{}' ", path.replace('\'', "''"))),
            Cmd => typed.push_str(&format!("\"{path}\" ")),
            Wsl if drive => *path = format!("/mnt/{}/{}", (path.as_bytes()[0] as char).to_ascii_lowercase(), path[3..].replace('\\', "/")),
            Wsl => return Err(refused("error-file-invalid")),
        }
    }
    if shell == Cmd && typed.matches('%').nth(1).is_some() {
        return Err(refused("error-file-invalid"));
    }
    if shell == Wsl { typed_paths(paths) } else { Ok(typed) }
}

async fn private_dir(link: &dyn FilesLink) -> Option<String> {
    let name = format!("rokan-{}", &random_uuid().ok()?.simple().to_string()[..16]);
    let tmp = format!("/tmp/{name}");
    if !link.windows() && private(link, &tmp).await {
        return Some(tmp);
    }
    let home = join(&link.home().await.ok()?, &format!(".{name}"));
    if link.windows() {
        return link.make_private_dir(home.clone()).await.is_ok().then_some(home);
    }
    private(link, &home).await.then_some(home)
}

async fn private(link: &dyn FilesLink, dir: &str) -> bool {
    link.make_private_dir(dir.to_owned()).await.is_ok()
        && link
            .lstat(dir.to_owned())
            .await
            .is_ok_and(|meta| meta.kind == Kind::Dir && meta.mode.is_some_and(|mode| mode & 0o777 == 0o700))
}

fn sendable(name: &str, utf8: bool) -> String {
    let kept = |c: char| c.is_ascii_alphanumeric() || (utf8 && c.is_alphanumeric()) || matches!(c, '.' | '_' | '-');
    let name: String = name.chars().map(|c| if kept(c) { c } else { '_' }).collect();
    match name.chars().all(|c| c == '.') {
        true => "file".to_owned(),
        false => name,
    }
}

fn unique(name: String, taken: &mut HashSet<String>) -> String {
    let (stem, extension) = name.split_at(name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len()));
    let (mut candidate, mut n) = (name.clone(), 1);
    while !taken.insert(candidate.to_lowercase()) {
        n += 1;
        candidate = format!("{stem}-{n}{extension}");
    }
    candidate
}

fn route_changed(e: &BackendError) -> bool {
    matches!(e, BackendError::Manager(ManagerError::Profile(ConnectionError::RouteChanged)))
}

fn refused(id: &'static str) -> AppError {
    app_error(&Text::new(id))
}

fn download_relative(path: &str, windows: bool) -> bool {
    path.split('/')
        .all(|name| !(matches!(name, "" | "." | "..") || windows && (name.contains(['\\', ':']) || name.ends_with(['.', ' ']) || windows_device(name))))
}

fn windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ');
    ["CON", "PRN", "AUX", "NUL"].iter().any(|d| stem.eq_ignore_ascii_case(d))
        || stem.split_at_checked(3).is_some_and(|(prefix, number)| {
            (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
                && (matches!(number.as_bytes(), [b'1'..=b'9']) || matches!(number, "¹" | "²" | "³"))
        })
}

fn folder(dir: &str, separator: char) -> String {
    format!("{}{separator}", dir.trim_end_matches(separator))
}

fn shown(dir: &Path, home: &Path, separator: char) -> String {
    folder(&tilde(dir, home), separator)
}

fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => Path::new("~").join(rest).to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

fn side(size: u64, modified: Option<u64>) -> String {
    match modified.and_then(|seconds| i64::try_from(seconds).ok()) {
        Some(seconds) => format!("{} · {}", format::bytes(size), format::date_time(seconds, &zone::system())),
        None => format::bytes(size),
    }
}

#[cfg(test)]
pub(crate) mod tests;
