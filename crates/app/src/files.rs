//! One remote browser per SSH session. Accept only newer `Sessions` snapshots. A reconnect can
//! point to a different host, so pin the first link's route per epoch and keep old rows inert
//! until that epoch has a listing. Never hold the model lock over I/O. `route()` is a local read.
//! Only evict the failed link by identity. Retry reads once on closure or timeout, never writes
//! (the server may have applied them). A lost move reply leaves just that rename unconfirmed.
//!
//! Take navigation tickets under the lock before dispatch. Only the latest in a connected epoch
//! can land. A sweep borrows the ticket and must still match the directory. Only its own stamp
//! can release its slot. Listings and change marks share a clock. For the same path, even a
//! failure must not displace a newer listing. Recheck for uncovered marks after every trip.
//! Writes fix paths under the lock and survive navigation. Wait for the original path and epoch
//! after an attempt. Register before checking coverage to avoid a lost wakeup. Moves mark both
//! directories on the same connection. Uploads match by connection and directory.
//!
//! Page and index revisions must match the snapshot. For actions, compare `dir` and `visit` for
//! equality and recheck visible, addressable names. A new epoch, path change, cleared listing
//! on failure or change of kind under a usable name invalidates the visit. A rename bar and a delete,
//! move or mode form also carry the revision they opened on: a name missing from any listing since then
//! is refused even if it is back, and a retry keeps that revision. A same-kind replacement between two
//! listings is indistinguishable. Resolve both parent directories for moves, leaving link rows intact.
//! A new name is selected on success unless the name bar was cancelled or opened again, or another
//! selection was made, since the request. Another failure of a directory already shown as failed
//! replaces the reason shown and is not returned as well.
//! A reveal can absorb the shell's first directory report so following won't undo it. Only a
//! missing path itself can evict a recent entry, and a pending upload protects it.
//! A navigation the user asked for shows its target once it has taken OPENING, so a quick one does not flash.
//! The target belongs to the ticket and goes with it. A row is named only while the listing that has it is shown.
//!
//! The folder under a resting pointer, or newly selected, is read ahead, one at a time and on a session of its own, so
//! that a folder that never answers holds up nothing else. It takes no ticket and asks and reports nothing. It is stamped
//! when it starts, like any listing, and only a user entering that folder takes it. The folder is then listed again behind
//! it, since the listing can be AHEAD old, and the same names change nothing. A read still under way is never waited for,
//! since its session can take longer to open than the folder to list: the user's own listing starts at once and whichever
//! ends first is shown. When that is the read ahead, the user's listing goes on as the one behind it. Any change made here
//! on the same connection is newer than every listing read ahead, whatever the path, since a link or a renamed parent can
//! lead to the same folder. Nothing is read ahead while the connection copies files, since it would share the bandwidth.
//!
//! `go` trims a typed path but not one equal to the current path, so an unedited path bar reopens a
//! directory whose name ends in whitespace; both still resolve, so a link path goes to its target.
//!
//! shortcut: changes match paths as text, so a browser showing the same directory through a
//! symbolic link (`/link` and `/real`) is not refreshed, and the empty subdirectories a folder upload
//! makes are only announced to the directory above its destination; a manual refresh shows them.
//! Compare resolved paths when that matters.
//!
//! shortcut: `set_mode` sets a row's mode by path, so a row swapped for another file between its
//! `lstat` and the request gets the mode, and on a server without `lsetstat@openssh.com` so does the
//! target of a symbolic link put in its place (the read-back reports it but cannot undo it); a chmod
//! of the same row in between is overwritten by the whole mode, since SFTP has no masked update. Set
//! the mode through a handle or a masked request once servers offer one.
//!
//! shortcut: a tree is removed path by path, so in a directory others can write, a subdirectory
//! swapped for a symbolic link after it was checked can still lead the removal outside (core's
//! `remove_tree` limit); remove by file identity once servers report one.

mod modes;
pub use modes::*;

use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{BResult, BackendError, BoxFuture, FilesLink};
use crate::errors::error_text;
use crate::format;
use crate::hosts::{ColumnDef, Hosts, SearchResult, natural};
use crate::i18n::{self, Arg, Text};
use crate::icons::Icon;
use crate::recents::Recents;
use crate::sessions::{ConfirmText, Sessions};
use crate::settings::{self, FileOpener, SortState};
use crate::sort::Columns;
use crate::text::TextQuery;
use crate::transfers::Transfers;
use jiff::tz::TimeZone;
use rokan_core::ssh::{Entry, FileError, Kind, Line, Route, SftpError, Shell, shown_path, windows_path, windows_target, windows_writable};
use rokan_core::zone;
use std::collections::HashMap;
use std::future::pending;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FilesStatus {
    None,
    Offline,
    Loading,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FileKind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FilesSnapshot {
    pub revision: u64,
    pub status: FilesStatus,
    pub path: String,
    pub total: u32,
    pub shown: u32,
    pub error: Option<String>,
    pub follow: bool,
    pub filter: String,
    pub sort: SortState,
    pub show_hidden: bool,
    pub columns: Vec<ColumnDef>,
    pub visit: u64,
    pub actionable: bool,
    pub windows: bool,
    pub opening: Option<FilesOpening>,
}

/// The directory a navigation is on its way to, and its row if it was entered from the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FilesOpening {
    pub path: String,
    pub row: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileRow {
    pub id: String,
    pub name: String,
    pub kind: FileKind,
    pub usable: bool,
    pub size: Option<u64>,
    pub size_text: String,
    pub modified: Option<i64>,
    pub modified_text: String,
    pub mode_text: String,
    pub owner: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FilesPage {
    pub revision: u64,
    pub rows: Vec<FileRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FileAction {
    Open,
    OpenBuiltIn,
    OpenExternal,
    Download,
    CopyPath,
    Rename,
    Move,
    Permissions,
    Delete,
    NewFolder,
    Upload,
    Refresh,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_action_destructive(action: FileAction) -> bool {
    action == FileAction::Delete
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_action_icon(action: FileAction) -> Icon {
    match action {
        FileAction::Open | FileAction::OpenExternal => Icon::ArrowSquareOut,
        FileAction::OpenBuiltIn => Icon::FileText,
        FileAction::Download => Icon::TrayArrowDown,
        FileAction::CopyPath => Icon::Copy,
        FileAction::Rename => Icon::PencilSimple,
        FileAction::Move => Icon::ArrowRight,
        FileAction::Permissions => Icon::Lock,
        FileAction::Delete => Icon::Trash,
        FileAction::NewFolder => Icon::FolderPlus,
        FileAction::Upload => Icon::TrayArrowUp,
        FileAction::Refresh => Icon::ArrowClockwise,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileMenuItem {
    pub action: FileAction,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileModes {
    pub mode: u32,
    pub mixed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileMoveFailure {
    pub row: String,
    pub name: String,
    pub text: String,
    pub unconfirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FilePlaces {
    pub revision: u64,
    pub indexes: Vec<Option<u32>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileReveal {
    pub session: String,
    pub dir: String,
    pub visit: u64,
    pub name: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Remote {
    pub connection: Uuid,
    pub connected: bool,
    pub epoch: u64,
    pub line: Option<Line>,
    pub cwd: Option<String>,
    pub shell: Option<Shell>,
}

pub(crate) struct Place {
    pub connection: Uuid,
    pub route: Route,
    pub dir: String,
}

pub(crate) struct Picked {
    pub name: String,
    pub path: String,
    pub kind: Kind,
    pub size: Option<u64>,
}

pub(crate) struct Source {
    pub path: String,
    pub name: String,
    pub folder: bool,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FollowPrompt {
    pub connection: String,
    pub text: ConfirmText,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Files {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    recents: Arc<Recents>,
    transfers: OnceLock<Weak<Transfers>>,
    sessions: OnceLock<Weak<Sessions>>,
    state: Mutex<State>,
    wake: Notify,
}

#[derive(Default)]
struct State {
    seq: u64,
    remote: HashMap<Uuid, Remote>,
    browsers: HashMap<Uuid, Browser>,
    selection: Selection,
    naming: u64,
    pointed: u64,
}

#[derive(Default)]
struct Selection {
    version: u64,
    place: Option<FilesPlace>,
    revision: u64,
    ids: Vec<String>,
    indexes: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FilesPlace {
    pub session: String,
    pub dir: String,
    pub visit: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FileBrowser {
    pub selection_version: u64,
    pub place: Option<FilesPlace>,
    pub session: Option<String>,
    pub snapshot: FilesSnapshot,
    pub selection: Vec<String>,
    pub indexes: Vec<u32>,
}

struct Browser {
    connection: Uuid,
    connected: bool,
    epoch: u64,
    listed: u64,
    visit: u64,
    cwd: Option<String>,
    ticket: u64,
    chase: Option<String>,
    held: bool,
    clock: u64,
    stamp: u64,
    marked: u64,
    sweeping: Option<Trip>,
    opening: Option<(u64, FilesOpening)>,
    wanted: Option<Step>,
    ahead: Option<Trip>,
    aheads: Vec<Ahead>,
    touched: u64,
    link: Option<Arc<dyn FilesLink>>,
    route: Option<Route>,
    windows: bool,
    phase: Phase,
    path: String,
    entries: Vec<Entry>,
    since: Vec<u64>,
    order: Vec<usize>,
    filter: String,
    view: Option<View>,
    revision: u64,
}

#[derive(Clone, PartialEq)]
struct View {
    sort: SortState,
    hidden: bool,
}

enum Phase {
    Loading,
    Ready,
    Failed(Text, Step),
}

#[derive(Clone)]
enum Step {
    Home,
    Go(String),
    Dir(String),
    Link(String),
    Reveal(Uuid, String),
}

enum Change {
    Make(String),
    Rename(String, String),
    Remove(Vec<(String, String, bool)>),
    Move(String, Vec<(String, String)>),
    Mode(u32, u32, Vec<(String, String, Kind)>),
}

#[derive(Clone)]
struct Trip {
    session: Uuid,
    connection: Uuid,
    ticket: Option<u64>,
    epoch: u64,
    stamp: u64,
    user: bool,
    sweep: bool,
    step: Step,
    from: String,
    dir: String,
}

#[derive(Clone)]
enum Halt {
    Void,
    Error(Text),
}

type Listing = (String, Vec<Entry>);

const OPENING: Duration = Duration::from_millis(100);
const DWELL: Duration = Duration::from_millis(100);
const AHEAD: Duration = Duration::from_secs(10);
const AHEAD_MAX: usize = 8;

struct Ahead {
    listing: Listing,
    stamp: u64,
    at: Instant,
}

const TABLE: &str = "files";

type Column = (&'static str, Option<&'static str>, u32, u32, u32, bool);

const SORT: Columns<Column, ()> = Columns(&COLUMNS, |c| (c.0, c.5.then_some(())));
const COLUMNS: [Column; 6] = [
    ("name", Some("files-column-name"), 256, 144, 0, true),
    ("size", Some("files-column-size"), 96, 72, 3, true),
    ("modified", Some("files-column-modified"), 128, 96, 2, true),
    ("mode", Some("files-column-mode"), 128, 96, 1, false),
    ("owner", Some("files-column-owner"), 96, 64, 1, false),
    ("actions", None, 64, 64, 0, false),
];

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Files {
    pub fn state(&self, session: String) -> FilesSnapshot {
        self.inner.snapshot(&mut self.inner.lock(), &session)
    }

    pub fn focused_state(&self, known_selection: Option<u64>) -> FileBrowser {
        self.inner.focused(known_selection, None)
    }

    pub fn select_rows(&self, place: FilesPlace, revision: u64, indexes: Vec<u32>) -> FileBrowser {
        self.inner.focused(None, Some((place, Pick::Rows(revision, indexes))))
    }

    pub fn select_ids(&self, place: FilesPlace, ids: Vec<String>) -> FileBrowser {
        self.inner.focused(None, Some((place, Pick::Ids(ids))))
    }

    pub fn rows(&self, session: String, offset: u32, limit: u32) -> FilesPage {
        let (tz, view, lang) = (zone::system(), self.inner.view(), i18n::current());
        let now = jiff::Timestamp::now().as_second();
        let mut state = self.inner.lock();
        let Some(browser) = arranged(&mut state, &session, &view) else {
            return FilesPage { revision: 0, rows: Vec::new() };
        };
        let start = (offset as usize).min(browser.order.len());
        let end = start.saturating_add(limit as usize).min(browser.order.len());
        FilesPage {
            revision: browser.revision,
            rows: browser.order[start..end]
                .iter()
                .map(|&i| row(i, &browser.entries[i], now, &tz, &lang))
                .collect(),
        }
    }

    pub async fn open(&self, session: String) -> Result<(), AppError> {
        self.inner.core.admit()?;
        let trip = self.inner.open(&session)?;
        self.inner.core.notify(ModelId::Files);
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                if let Some(trip) = trip {
                    inner.run(trip).await?;
                }
                Ok(())
            })
            .await
    }

    pub async fn go(&self, session: String, path: String) -> Result<(), AppError> {
        self.navigate(session, move |browser| {
            Ok(Some(Step::Go(if path == browser.path { path } else { path.trim().to_owned() })))
        })
        .await
        .map(drop)
    }

    pub async fn enter(&self, session: String, dir: String, visit: u64, row: String) -> Result<bool, AppError> {
        self.navigate(session, move |browser| {
            browser.on(&dir, visit)?;
            let at = browser.position(&row).ok_or_else(|| app_error(&Text::new("files-list-changed")))?;
            browser.step(at)
        })
        .await
    }

    /// The row under the pointer, or none. Its folder is read ahead once the pointer has rested on it.
    pub fn point(&self, place: FilesPlace, row: Option<String>) {
        let token = {
            let mut state = self.inner.lock();
            state.pointed += 1;
            if let Some(browser) = parse(&place.session).and_then(|id| state.browsers.get_mut(&id)) {
                browser.wanted = None;
            }
            state.pointed
        };
        let (Some(row), inner) = (row, self.inner.clone()) else { return };
        drop(self.inner.core.spawn(async move {
            sleep(DWELL).await;
            if inner.lock().pointed == token {
                inner.want(&place, &row);
            }
        }));
    }

    pub async fn make_folder(&self, session: String, dir: String, visit: u64, name: String) -> Result<(), AppError> {
        self.name_entry(FilesPlace { session, dir, visit }, None, name).await
    }

    pub async fn rename(&self, session: String, dir: String, visit: u64, revision: u64, row: String, name: String) -> Result<(), AppError> {
        self.name_entry(FilesPlace { session, dir, visit }, Some((revision, row)), name).await
    }

    pub fn cancel_naming(&self) {
        self.inner.lock().naming += 1;
    }

    pub async fn delete(&self, session: String, dir: String, visit: u64, revision: u64, rows: Vec<String>) -> Result<(), AppError> {
        self.write(session, dir, visit, move |browser| {
            let shown = browser.shown();
            let picked = rows.iter().map(|row| {
                browser
                    .kept(&shown, revision, row)
                    .map(|(entry, path)| (entry.name.clone(), path, entry.meta.kind == Kind::Dir))
            });
            Ok(Some(Change::Remove(picked.collect::<Result<_, _>>()?)))
        })
        .await
        .map(drop)
    }

    pub async fn move_entries(
        &self,
        session: String,
        dir: String,
        visit: u64,
        revision: u64,
        rows: Vec<String>,
        to: String,
    ) -> Result<Vec<FileMoveFailure>, AppError> {
        self.write(session, dir, visit, move |browser| {
            let shown = browser.shown();
            let picked = rows
                .iter()
                .map(|row| browser.kept(&shown, revision, row).map(|(entry, _)| (row.clone(), entry.name.clone())));
            Ok(Some(Change::Move(to, picked.collect::<Result<_, _>>()?)))
        })
        .await
    }

    pub async fn set_mode(&self, place: FilesPlace, revision: u64, rows: Vec<String>, mask: u32, bits: u32) -> Result<(), AppError> {
        let mask = mask & 0o777;
        self.write(place.session, place.dir, place.visit, move |browser| {
            let shown = browser.shown();
            let picked = rows.iter().map(|row| {
                let (entry, path) = browser.kept(&shown, revision, row)?;
                plain(entry)?;
                Ok((entry.name.clone(), path, entry.meta.kind))
            });
            let picked = picked.collect::<Result<_, AppError>>()?;
            Ok((mask != 0).then_some(Change::Mode(mask, bits & mask, picked)))
        })
        .await
        .map(drop)
    }

    pub fn copy_paths(&self, session: String, dir: String, visit: u64, rows: Vec<String>) -> Result<String, AppError> {
        let windows = self.state(session.clone()).windows;
        let paths = self.listed(&session, &dir, visit, &rows, |_, path| Ok(if windows { shown_path(&path) } else { path }))?;
        Ok(paths.join("\n"))
    }

    pub fn modes(&self, session: String, dir: String, visit: u64, rows: Vec<String>) -> Result<FileModes, AppError> {
        let modes = self.listed(&session, &dir, visit, &rows, |entry, _| plain(entry).map(|()| entry.meta.mode))?;
        let (all, any) = modes.into_iter().fold((0o777, 0), |(all, any), mode| match mode {
            Some(mode) => (all & mode, any | (mode & 0o777)),
            None => (0, 0o777),
        });
        Ok(FileModes {
            mode: all & any,
            mixed: any & !all,
        })
    }

    /// Whether files can be dropped on the folder `into` of the listing, or on the listing itself. The list of the drives
    /// of Windows takes none, its drives do.
    pub fn can_drop(&self, place: FilesPlace, into: Option<String>) -> bool {
        let view = self.inner.view();
        let mut state = self.inner.lock();
        arranged(&mut state, &place.session, &view).is_some_and(|browser| {
            let drives = browser.windows && browser.path == "/";
            browser.connected && browser.on(&place.dir, place.visit).is_ok() && (browser.writable(&browser.path) || drives && into.is_some())
        })
    }

    pub fn menu(&self, session: String, dir: String, visit: u64, rows: Vec<String>) -> Vec<FileMenuItem> {
        use FileAction::{CopyPath, Delete, Download, Move, NewFolder, Open, OpenBuiltIn, OpenExternal, Permissions, Refresh, Rename, Upload};
        let other = match self.inner.core.settings.file_opener() {
            FileOpener::BuiltIn => OpenExternal,
            FileOpener::External => OpenBuiltIn,
        };
        let view = self.inner.view();
        let mut state = self.inner.lock();
        let Some(browser) = arranged(&mut state, &session, &view) else {
            return Vec::new();
        };
        let on = browser.on(&dir, visit).is_ok();
        let ok = browser.connected && on;
        let writable = ok && browser.writable(&browser.path);
        let kinds: Vec<Option<Kind>> = if on && !rows.is_empty() {
            let shown = browser.shown();
            rows.iter()
                .map(|row| browser.pick(&shown, row).ok().map(|(entry, _)| entry.meta.kind))
                .collect()
        } else {
            Vec::new()
        };
        let one = match kinds.as_slice() {
            [Some(kind)] if ok => Some(*kind),
            _ => None,
        };
        let item = |action, enabled| FileMenuItem { action, enabled };
        let listed = !kinds.is_empty() && kinds.iter().all(Option::is_some);
        let all = ok && listed;
        let plain = kinds.iter().all(|kind| matches!(kind, Some(Kind::File | Kind::Dir)));
        let mut items = Vec::new();
        if !rows.is_empty() {
            items.extend([
                item(Open, matches!(one, Some(Kind::Dir | Kind::Symlink | Kind::File))),
                item(other, matches!(one, Some(Kind::Symlink | Kind::File))),
                item(Download, all && !kinds.contains(&Some(Kind::Other))),
                item(CopyPath, listed),
                item(Rename, writable && one.is_some()),
                item(Move, writable && all),
                item(Permissions, writable && all && plain),
                item(Delete, writable && all),
            ]);
        }
        items.extend([item(NewFolder, writable), item(Upload, writable), item(Refresh, browser.connected)]);
        items
    }

    pub fn locate(&self, session: String, rows: Vec<String>) -> FilePlaces {
        let view = self.inner.view();
        let mut state = self.inner.lock();
        let Some(browser) = arranged(&mut state, &session, &view) else {
            return FilePlaces {
                revision: 0,
                indexes: vec![None; rows.len()],
            };
        };
        let shown = browser.shown();
        FilePlaces {
            revision: browser.revision,
            indexes: rows.iter().map(|row| shown.get(row).map(|&at| at as u32)).collect(),
        }
    }

    pub async fn up(&self, session: String) -> Result<(), AppError> {
        self.navigate(session, |browser| Ok(browser.up())).await.map(drop)
    }

    pub async fn home(&self, session: String) -> Result<(), AppError> {
        self.navigate(session, |_| Ok(Some(Step::Home))).await.map(drop)
    }

    pub async fn refresh(&self, session: String) -> Result<(), AppError> {
        let empty = parse(&session)
            .and_then(|id| self.inner.lock().browsers.get(&id).map(|b| b.path.is_empty()))
            .unwrap_or(true);
        if empty {
            return self.open(session).await;
        }
        self.navigate(session, |browser| Ok(Some(Step::Dir(browser.path.clone())))).await.map(drop)
    }

    pub async fn set_follow(&self, on: bool) -> Result<(), AppError> {
        let written = self.inner.core.settings.set_files_follow(on)?;
        let trips = {
            let mut state = self.inner.lock();
            let mut trips = Vec::new();
            for (id, browser) in state.browsers.iter_mut().filter(|(_, browser)| on && browser.connected) {
                if let Some(cwd) = browser.cwd.clone().filter(|cwd| *cwd != browser.path) {
                    trips.push(browser.follow(*id, cwd));
                }
            }
            trips
        };
        self.inner.core.notify(ModelId::Files);
        self.inner.spawn(trips);
        settings::wait(written).await
    }

    /// What to ask before the host's terminals report their directory. The error says why that would not help.
    pub fn follow_prompt(&self, session: String) -> Result<FollowPrompt, AppError> {
        let found = parse(&session).and_then(|id| {
            let state = self.inner.lock();
            state.remote.get(&id).map(|remote| (remote.connection, remote.line))
        });
        let windows = found.is_some_and(|(id, line)| line.is_some_and(|line| self.inner.core.backend.line_windows(id, line)));
        let integrated = |id| self.inner.hosts.profile(id, |profile| profile.options.shell_integration);
        let refused = |key| Err(AppError::Failed { message: i18n::t(key) });
        match found {
            _ if windows => refused("ui-files-follow-windows"),
            Some((id, _)) if integrated(id) == Some(false) => Ok(FollowPrompt {
                connection: id.to_string(),
                text: ConfirmText {
                    title: i18n::t("ui-files-follow-enable-title"),
                    message: i18n::t("ui-files-follow-enable-note"),
                    action: i18n::t("ui-monitor-enable"),
                },
            }),
            _ => refused("ui-files-follow-silent"),
        }
    }

    pub async fn enable_follow(&self, connection: String) -> Result<(), AppError> {
        self.inner.hosts.enable_shell_integration(connection).await?;
        if self.inner.core.settings.files_follow() {
            return Ok(());
        }
        self.set_follow(true).await
    }

    pub fn set_filter(&self, session: String, text: String) {
        let view = self.inner.view();
        {
            let mut state = self.inner.lock();
            if let Some(browser) = parse(&session).and_then(|id| state.browsers.get_mut(&id)) {
                browser.filter = text;
                browser.arrange(&view);
            }
        }
        self.inner.core.notify(ModelId::Files);
    }

    pub async fn set_sort(&self, column: String, ascending: bool) -> Result<(), AppError> {
        let (_, written) = SORT.set(&self.inner.core, TABLE, Some(column), ascending, None)?;
        self.inner.core.notify(ModelId::Files);
        settings::wait(written).await
    }

    pub async fn set_show_hidden(&self, on: bool) -> Result<(), AppError> {
        let written = self.inner.core.settings.set_files_show_hidden(on)?;
        self.inner.core.notify(ModelId::Files);
        settings::wait(written).await
    }

    pub fn search(&self, query: String) -> Vec<SearchResult> {
        self.inner.recents.search(&query, &self.inner.hosts, |recent| {
            let (dir, name) = recent.path.rsplit_once('/')?;
            self.inner
                .lock()
                .browsers
                .values()
                .filter(|browser| browser.connection == recent.connection && browser.path == if dir.is_empty() { "/" } else { dir })
                .find_map(|browser| browser.entries.iter().find(|entry| entry.name == name && entry.addressable).and_then(size))
        })
    }

    pub fn recent_connection(&self, id: String) -> Result<String, AppError> {
        self.inner
            .recents
            .get(&id, &self.inner.hosts)
            .map(|recent| recent.connection.to_string())
            .inspect_err(|_| {
                let recents = self.inner.recents.clone();
                drop(self.inner.core.spawn(async move {
                    let _ = recents.reload().await;
                }));
            })
    }

    pub async fn reveal(&self, session: String, id: String) -> Result<Option<FileReveal>, AppError> {
        let result = self.reveal_recent(session, id).await;
        if result.is_err() {
            let _ = self.reload_recent().await;
        }
        result
    }
}

impl Files {
    pub(crate) async fn reload_recent(&self) -> Result<(), AppError> {
        let recents = self.inner.recents.clone();
        self.inner.core.exec(async move { recents.reload().await }).await
    }

    async fn reveal_recent(&self, session: String, id: String) -> Result<Option<FileReveal>, AppError> {
        let recent = self.inner.recents.get(&id, &self.inner.hosts)?;
        let trip = {
            let mut state = self.inner.lock();
            let (id, browser) = connected(&mut state, &session)?;
            if browser.connection != recent.connection {
                return Err(app_error(&Text::new("files-no-session")));
            }
            browser.held |= browser.cwd.is_none();
            browser.trip(id, Step::Reveal(recent.id, recent.path.clone()), true)
        };
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                if let Err(error) = inner.run(trip.clone()).await {
                    let _ = inner.with(&trip, |browser| browser.held = false);
                    return Err(error);
                }
                inner.revealed(&trip, &recent.path)
            })
            .await
    }
}

impl Files {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, recents: Arc<Recents>) -> Arc<Files> {
        Arc::new(Files {
            inner: Arc::new(Inner {
                hosts,
                recents,
                transfers: OnceLock::new(),
                sessions: OnceLock::new(),
                core,
                state: Mutex::default(),
                wake: Notify::new(),
            }),
        })
    }

    pub(crate) fn used(&self, connection: Uuid, used: Vec<(bool, String)>) {
        self.inner.recents.record(connection, used);
    }

    pub(crate) fn attach_sessions(&self, sessions: &Arc<Sessions>) {
        self.inner.sessions.set(Arc::downgrade(sessions)).unwrap();
    }

    pub(crate) fn attach_transfers(&self, transfers: &Arc<Transfers>) {
        self.inner.transfers.set(Arc::downgrade(transfers)).unwrap();
    }

    pub(crate) fn forget_recent(&self) {
        self.inner.recents.forget();
    }

    pub(crate) fn update_sessions(&self, seq: u64, mut remote: HashMap<Uuid, Remote>) -> bool {
        let follow = self.inner.core.settings.files_follow();
        for now in remote.values_mut() {
            now.cwd = now.cwd.take().map(|cwd| literal(&cwd));
        }
        let trips = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            if seq <= state.seq {
                return false;
            }
            state.seq = seq;
            state.browsers.retain(|id, _| remote.contains_key(id));
            let mut trips = Vec::new();
            for (id, browser) in &mut state.browsers {
                let now = &remote[id];
                let reported = now.cwd.clone().filter(|_| follow);
                let moved = now.cwd != browser.cwd;
                let absorbed = browser.held && now.cwd.is_some();
                browser.held &= now.cwd.is_none();
                browser.connected = now.connected;
                browser.cwd = now.cwd.clone();
                if !now.connected || now.epoch > browser.epoch {
                    (browser.wanted, browser.aheads) = (None, Vec::new());
                }
                if !now.connected {
                    browser.link = None;
                } else if now.epoch > browser.epoch {
                    (browser.epoch, browser.link, browser.route, browser.held) = (now.epoch, None, None, false);
                    browser.visit += 1;
                    trips.push(match reported {
                        _ if browser.path.is_empty() => browser.trip(*id, start(follow, &now.cwd), false),
                        Some(cwd) if cwd != browser.path => browser.follow(*id, cwd),
                        _ => browser.trip(*id, Step::Dir(browser.path.clone()), false),
                    });
                } else if let Some(cwd) = reported.filter(|_| moved && !absorbed) {
                    if cwd != browser.path {
                        trips.push(browser.follow(*id, cwd));
                    } else if browser.chase.take_if(|chase| *chase != browser.path).is_some() {
                        match browser.renew(*id) {
                            Some(trip) => trips.push(trip),
                            None => browser.ticket += 1,
                        }
                    }
                }
            }
            state.remote = remote;
            trips
        };
        self.inner.wake.notify_waiters();
        self.inner.spawn(trips);
        true
    }

    async fn navigate(&self, session: String, plan: impl FnOnce(&Browser) -> Result<Option<Step>, AppError> + Send + 'static) -> Result<bool, AppError> {
        let trip = {
            let mut state = self.inner.lock();
            let (id, browser) = connected(&mut state, &session)?;
            match plan(browser)? {
                Some(step) => browser.trip(id, step, true),
                None => return Ok(false),
            }
        };
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.run(trip).await }).await
    }

    async fn name_entry(&self, place: FilesPlace, row: Option<(u64, String)>, name: String) -> Result<(), AppError> {
        let naming = {
            let mut state = self.inner.lock();
            state.naming += 1;
            state.naming
        };
        self.write(place.session.clone(), place.dir.clone(), place.visit, |browser| {
            let from = if let Some((revision, row)) = row {
                let (entry, from) = browser.kept(&browser.shown(), revision, &row)?;
                if entry.name == name {
                    return Ok(None);
                }
                Some(from)
            } else {
                None
            };
            browser.fresh(&name)?;
            let path = join(&browser.path, &name);
            Ok(Some(match from {
                Some(from) => Change::Rename(from, path),
                None => Change::Make(path),
            }))
        })
        .await?;
        self.inner.focused(None, Some((place, Pick::Named(naming, name))));
        Ok(())
    }

    async fn write(
        &self,
        session: String,
        dir: String,
        visit: u64,
        plan: impl FnOnce(&Browser) -> Result<Option<Change>, AppError>,
    ) -> Result<Vec<FileMoveFailure>, AppError> {
        let (trip, change) = {
            let mut state = self.inner.lock();
            let (id, browser) = connected(&mut state, &session)?;
            browser.on(&dir, visit)?;
            match plan(browser)? {
                Some(change) => (browser.pass(id, Step::Dir(dir), true), change),
                None => return Ok(Vec::new()),
            }
        };
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let link = inner.link(&trip).await.map_err(halted)?;
                let done = inner.change(&trip, &link, change).await;
                inner.relist(&trip).await;
                done
            })
            .await
    }

    fn listed<T>(
        &self,
        session: &str,
        dir: &str,
        visit: u64,
        rows: &[String],
        each: impl Fn(&Entry, String) -> Result<T, AppError>,
    ) -> Result<Vec<T>, AppError> {
        let state = self.inner.lock();
        let browser = parse(session).and_then(|id| state.browsers.get(&id));
        let browser = browser.ok_or_else(|| app_error(&Text::new("files-no-session")))?;
        browser.on(dir, visit)?;
        let shown = browser.shown();
        rows.iter()
            .map(|row| browser.pick(&shown, row).and_then(|(entry, path)| each(entry, path)))
            .collect()
    }

    pub(crate) fn place(&self, session: &str, dir: &str, visit: u64, into: Option<&str>) -> Result<Place, AppError> {
        let mut state = self.inner.lock();
        let (_, browser) = connected(&mut state, session)?;
        let mut place = browser.place(dir, visit)?;
        if let Some(row) = into {
            place.dir = match browser.pick(&browser.shown(), row)? {
                (entry, dir) if entry.meta.kind == Kind::Dir => dir,
                _ => return Err(app_error(&Text::new("files-list-changed"))),
            };
        }
        if !browser.writable(&place.dir) {
            return Err(app_error(&error_text(&invalid())));
        }
        Ok(place)
    }

    pub(crate) fn picked(&self, place: &FilesPlace, row: &str) -> Result<(Place, Picked), AppError> {
        let mut state = self.inner.lock();
        let (_, browser) = connected(&mut state, &place.session)?;
        let (entry, path) = browser.pick(&browser.shown(), row)?;
        let picked = Picked {
            name: entry.name.clone(),
            path,
            kind: entry.meta.kind,
            size: entry.meta.size,
        };
        Ok((browser.place(&place.dir, place.visit)?, picked))
    }

    pub(crate) async fn sources(&self, session: &str, dir: &str, visit: u64, rows: &[String]) -> Result<(Place, Vec<Source>), AppError> {
        let (trip, place, picked) = {
            let mut state = self.inner.lock();
            let (id, browser) = connected(&mut state, session)?;
            let place = browser.place(dir, visit)?;
            let shown = browser.shown();
            let picked = rows.iter().map(|row| {
                browser
                    .pick(&shown, row)
                    .map(|(entry, path)| (entry.name.clone(), path, entry.meta.kind, entry.meta.size))
            });
            let picked: Vec<_> = picked.collect::<Result<_, _>>()?;
            (browser.pass(id, Step::Dir(place.dir.clone()), true), place, picked)
        };
        let mut sources = Vec::new();
        for (name, path, kind, size) in picked {
            let (target, size) = match kind {
                Kind::Symlink => {
                    let meta = self.inner.read(&trip, |link| link.stat(path.clone())).await.map_err(halted)?;
                    (meta.kind, meta.size)
                }
                _ => (kind, size),
            };
            let folder = is_folder(kind, target, &name).map_err(|text| app_error(&text))?;
            let size = size.filter(|_| !folder);
            sources.push(Source { path, name, folder, size });
        }
        Ok((place, sources))
    }

    pub(crate) fn changed(&self, connection: Uuid, dir: &str) {
        self.inner.changed(connection, |_, browser| browser.path == dir);
    }

    pub(crate) fn remote(&self, session: &str) -> Option<Remote> {
        self.inner.lock().remote.get(&parse(session)?).cloned()
    }

    #[cfg(test)]
    pub(crate) fn seq(&self) -> u64 {
        self.inner.lock().seq
    }
}

pub(crate) fn is_folder(kind: Kind, target: Kind, name: &str) -> Result<bool, Text> {
    let refused = |id| Err(Text::new(id).arg("name", Arg::Str(name.to_owned())));
    match (kind, target) {
        (_, Kind::File) => Ok(false),
        (Kind::Dir, _) => Ok(true),
        (Kind::Symlink, Kind::Dir) => refused("transfer-folder-link"),
        _ => refused("files-special"),
    }
}

enum Pick {
    Rows(u64, Vec<u32>),
    Ids(Vec<String>),
    Named(u64, String),
}

impl Inner {
    fn snapshot(&self, state: &mut State, session: &str) -> FilesSnapshot {
        let (lang, follow, view) = (i18n::current(), self.core.settings.files_follow(), self.view());
        match arranged(state, session, &view) {
            Some(browser) => browser.snapshot(follow, view, &lang),
            None => FilesSnapshot {
                revision: 0,
                status: FilesStatus::None,
                path: String::new(),
                total: 0,
                shown: 0,
                error: None,
                follow,
                filter: String::new(),
                sort: view.sort,
                show_hidden: view.hidden,
                columns: columns(&lang),
                visit: 0,
                actionable: false,
                windows: false,
                opening: None,
            },
        }
    }

    fn focused(self: &Arc<Self>, known_selection: Option<u64>, pick: Option<(FilesPlace, Pick)>) -> FileBrowser {
        let id = self.sessions.get().and_then(Weak::upgrade).and_then(|sessions| sessions.focused_ssh());
        let session = id.map(|id| id.to_string());
        let mut state = self.lock();
        let snapshot = self.snapshot(&mut state, session.as_deref().unwrap_or_default());
        let place = session.as_ref().filter(|_| !snapshot.path.is_empty()).map(|session| FilesPlace {
            session: session.clone(),
            dir: snapshot.path.clone(),
            visit: snapshot.visit,
        });
        let State {
            browsers, selection, naming, ..
        } = &mut *state;
        let mut changed = false;
        if let (Some(here), Some(browser)) = (&place, id.and_then(|id| browsers.get_mut(&id))) {
            let same = selection.place.as_ref().is_some_and(|old| old.session == here.session && old.dir == here.dir);
            let current = |pick: &Pick| !matches!(pick, Pick::Named(token, _) if token != naming);
            let pick = pick.filter(|(at, pick)| at == here && current(pick)).map(|(_, pick)| pick);
            let explicit = pick.is_some();
            let indexes = match pick {
                Some(Pick::Rows(revision, mut indexes)) if revision == snapshot.revision => {
                    indexes.sort_unstable();
                    indexes.dedup();
                    if indexes.last().is_some_and(|&i| i >= snapshot.shown) {
                        indexes.clear();
                    }
                    Some(indexes)
                }
                Some(Pick::Ids(ids)) => Some(browser.indexes(&ids)),
                Some(Pick::Named(_, name)) => Some(browser.indexes(&[name])),
                _ if !same => Some(Vec::new()),
                _ if selection.place != place || selection.revision != snapshot.revision => Some(browser.indexes(&selection.ids)),
                _ => None,
            };
            if let Some(indexes) = indexes {
                let ids = indexes
                    .iter()
                    .map(|&at| {
                        let i = browser.order[at as usize];
                        row_id(i, &browser.entries[i])
                    })
                    .collect::<Vec<_>>();
                let different = selection.ids != ids || selection.indexes != indexes;
                changed = explicit && different;
                *naming += u64::from(changed);
                if let ([at], true) = (&indexes[..], changed) {
                    browser.want(*at as usize);
                }
                *selection = Selection {
                    version: selection.version + u64::from(different),
                    place: place.clone(),
                    revision: snapshot.revision,
                    ids,
                    indexes,
                };
            }
        } else {
            selection.version += u64::from(!selection.ids.is_empty());
            selection.place = None;
            selection.ids.clear();
            selection.indexes.clear();
        }
        let send = known_selection != Some(selection.version);
        let result = FileBrowser {
            selection_version: selection.version,
            place,
            session,
            snapshot,
            selection: if send { selection.ids.clone() } else { vec![] },
            indexes: if send { selection.indexes.clone() } else { vec![] },
        };
        drop(state);
        if changed {
            self.core.notify_only(ModelId::Files);
        }
        if let Some(id) = id.filter(|_| changed) {
            self.look_ahead(id);
        }
        result
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn view(&self) -> View {
        let sort = SORT
            .saved(self.core.settings.table(TABLE).as_ref())
            .map(|(sort, ())| sort)
            .unwrap_or_else(|| SortState {
                column: COLUMNS[0].0.to_owned(),
                ascending: true,
            });
        View {
            sort,
            hidden: self.core.settings.files_show_hidden(),
        }
    }

    fn notify(&self) {
        self.core.notify(ModelId::Files);
        self.wake.notify_waiters();
    }

    fn changed(self: &Arc<Self>, connection: Uuid, shown: impl Fn(Uuid, &Browser) -> bool) {
        let trips = {
            let mut state = self.lock();
            state.touch(connection);
            let shown = state
                .browsers
                .iter_mut()
                .filter(|(id, browser)| browser.connection == connection && shown(**id, browser));
            shown
                .filter_map(|(id, browser)| {
                    browser.mark();
                    browser.sweep(*id)
                })
                .collect()
        };
        self.wake.notify_waiters();
        self.spawn(trips);
    }

    fn want(self: &Arc<Self>, place: &FilesPlace, row: &str) {
        let id = {
            let mut state = self.lock();
            let Ok((id, browser)) = connected(&mut state, &place.session) else { return };
            let at = browser.on(&place.dir, place.visit).ok().and_then(|()| browser.position(row));
            let Some(at) = at else { return };
            browser.want(at);
            id
        };
        self.look_ahead(id);
    }

    fn look_ahead(self: &Arc<Self>, session: Uuid) {
        let wanted = self
            .lock()
            .browsers
            .get(&session)
            .filter(|browser| browser.wanted.is_some())
            .map(|browser| browser.connection);
        let Some(connection) = wanted else { return };
        let transfers = self.transfers.get().and_then(Weak::upgrade);
        if transfers.is_some_and(|transfers| transfers.running(connection)) {
            return;
        }
        let Some((trip, dir, route)) = self.lock().browsers.get_mut(&session).and_then(|browser| browser.look_ahead(session)) else {
            return;
        };
        let link = matches!(trip.step, Step::Link(_));
        let inner = self.clone();
        drop(self.core.spawn(async move {
            let listed = inner.core.backend.list_ahead(route, dir.clone(), link).await;
            let kept = {
                let mut state = inner.lock();
                let Some(browser) = state.browsers.get_mut(&session) else { return };
                browser.ahead.take_if(|ahead| ahead.stamp == trip.stamp);
                match listed {
                    Some(entries) if browser.current(&trip) && trip.stamp > browser.touched && !browser.older(&trip, &dir) => {
                        browser.keep((dir, entries), trip.stamp);
                        true
                    }
                    _ => false,
                }
            };
            inner.wake.notify_waiters();
            inner.look_ahead(session);
            if kept {
                let (runtime, inner) = (inner.core.runtime.clone(), Arc::downgrade(&inner));
                runtime.spawn(async move {
                    sleep(AHEAD).await;
                    if let Some(inner) = inner.upgrade()
                        && let Some(browser) = inner.lock().browsers.get_mut(&session)
                    {
                        browser.aheads.retain(Ahead::fresh);
                    }
                });
            }
        }));
    }

    async fn read_ahead(&self, trip: &Trip) -> Ahead {
        let Some(path) = trip.entered() else { return pending().await };
        loop {
            let mut woken = pin!(self.wake.notified());
            woken.as_mut().enable();
            match self.with(trip, |browser| browser.take(path)) {
                Ok(Some(ahead)) => return ahead,
                Ok(None) => woken.await,
                Err(_) => return pending().await,
            }
        }
    }

    fn spawn(self: &Arc<Self>, trips: Vec<Trip>) {
        for trip in trips {
            let inner = self.clone();
            drop(self.core.spawn(async move { inner.run(trip).await }));
        }
    }

    fn open(&self, session: &str) -> Result<Option<Trip>, AppError> {
        let follow = self.core.settings.files_follow();
        let mut guard = self.lock();
        let state = &mut *guard;
        let found = parse(session).and_then(|id| Some((id, state.remote.get(&id)?)));
        let (id, now) = found.ok_or_else(|| app_error(&Text::new("files-no-session")))?;
        let fresh = !state.browsers.contains_key(&id);
        let browser = state.browsers.entry(id).or_insert_with(|| Browser::new(now));
        let step = match &browser.phase {
            _ if fresh => start(follow, &now.cwd),
            Phase::Failed(_, step) => step.clone(),
            _ => return Ok(None),
        };
        Ok(browser.connected.then(|| browser.trip(id, step, false)))
    }

    async fn run(self: &Arc<Self>, trip: Trip) -> Result<bool, AppError> {
        let started = trip.clone();
        let inner = self.clone();
        let mut walk = Box::pin(async move {
            let mut trip = trip;
            let walked = inner.walk(&mut trip).await;
            (trip, walked)
        });
        let (mut ahead, mut opening) = (pin!(self.read_ahead(&started)), pin!(sleep(OPENING)));
        let mut announced = false;
        let ahead = loop {
            tokio::select! {
                biased;
                (trip, walked) = &mut walk => return self.land(trip, walked, started.stamp, None),
                ahead = &mut ahead => break ahead,
                () = &mut opening, if !announced => {
                    self.announce(&started);
                    announced = true;
                }
            }
        };
        let (dir, began) = (ahead.listing.0.clone(), started.stamp);
        let behind = started.clone().behind(dir.clone());
        let trip = Trip {
            stamp: ahead.stamp,
            ..started.clone()
        };
        let shown = self.land(trip, Ok(Some(ahead.listing)), began, Some(behind));
        let inner = self.clone();
        drop(self.core.spawn(async move {
            let (trip, walked) = walk.await;
            inner.land(trip.behind(dir), walked, began, None)
        }));
        shown
    }

    fn land(self: &Arc<Self>, trip: Trip, walked: Result<Option<Listing>, Halt>, began: u64, behind: Option<Trip>) -> Result<bool, AppError> {
        let view = self.view();
        let mut state = self.lock();
        let Some(browser) = state.browsers.get_mut(&trip.session) else {
            return Ok(true);
        };
        browser.sweeping.take_if(|kept| kept.stamp == trip.stamp);
        let cleared = !trip.sweep && browser.current(&trip) && browser.opening.take().is_some();
        let (mut again, mut used, mut same) = (None, None, false);
        let (result, landed) = match walked {
            _ if !browser.current(&trip) => (Ok(true), false),
            Ok(None) => {
                again = browser.renew(trip.session);
                (Ok(false), false)
            }
            Ok(Some(listing)) if !browser.older(&trip, &listing.0) => {
                used = trip.user.then(|| listing.0.clone());
                same = trip.sweep && browser.shows(&listing);
                match same {
                    true => browser.stamp = trip.stamp,
                    false => browser.show(listing, trip.stamp, &view),
                }
                if let Some(behind) = behind {
                    browser.marked = behind.stamp;
                    browser.sweeping = Some(behind);
                } else if trip.stamp != began {
                    browser.mark();
                }
                (Ok(true), !same)
            }
            Err(Halt::Error(text)) if trip.user && !matches!(browser.phase, Phase::Loading) && !browser.failed(&trip.dir) => {
                again = browser.renew(trip.session);
                (Err(app_error(&text)), false)
            }
            Err(Halt::Error(text)) if !browser.older(&trip, &trip.dir) => {
                let error = (trip.user && matches!(browser.phase, Phase::Loading)).then(|| app_error(&text));
                browser.fail(trip.dir, text, trip.step);
                (error.map_or(Ok(true), Err), true)
            }
            _ => (Ok(true), false),
        };
        let again = again.or_else(|| browser.sweep(trip.session));
        drop(state);
        if landed || cleared {
            self.notify();
        } else if same {
            self.wake.notify_waiters();
        }
        if let Some(dir) = used {
            self.recents.record(trip.connection, vec![(true, dir)]);
        }
        self.spawn(again.into_iter().collect());
        result
    }

    fn announce(&self, trip: &Trip) {
        let Some(opening) = trip.opening() else { return };
        if self.with(trip, |browser| browser.opening = Some((browser.ticket, opening))).is_ok() {
            self.notify();
        }
    }

    fn revealed(&self, trip: &Trip, path: &str) -> Result<Option<FileReveal>, AppError> {
        let (view, lang) = (self.view(), i18n::current());
        let mut state = self.lock();
        let browser = state.browsers.get_mut(&trip.session).ok_or_else(|| app_error(&Text::new("files-no-session")))?;
        if !browser.connected {
            return Err(app_error(&Text::new("files-not-connected")));
        }
        if !browser.current(trip) || !matches!(browser.phase, Phase::Ready) {
            return Ok(None);
        }
        let name = (browser.path != path).then(|| path.rsplit('/').next().unwrap_or(path).to_owned());
        let hidden = name.as_ref().is_some_and(|name| name.starts_with('.') && !view.hidden);
        let filtered = !browser.filter.is_empty();
        browser.filter.clear();
        browser.arrange(&view);
        let revealed = FileReveal {
            session: trip.session.to_string(),
            dir: browser.path.clone(),
            visit: browser.visit,
            name: name.filter(|name| browser.shown().contains_key(name)),
            note: hidden.then(|| Text::new("files-reveal-hidden").render(&lang)),
        };
        drop(state);
        if filtered {
            self.notify();
        }
        Ok(Some(revealed))
    }

    async fn walk(&self, trip: &mut Trip) -> Result<Option<Listing>, Halt> {
        if let Some(path) = trip.entered()
            && let Some(ahead) = self.with(trip, |browser| browser.take(path))?
        {
            trip.stamp = ahead.stamp;
            return Ok(Some(ahead.listing));
        }
        let dir = match trip.step.clone() {
            Step::Home => self.read(trip, |link| link.home()).await?,
            Step::Go(typed) => {
                let opened = self.link(trip).await;
                let windows = opened.as_ref().is_ok_and(|link| link.windows());
                let typed = if windows {
                    native(&typed).map_err(|e| Halt::Error(error_text(&e)))?
                } else {
                    typed
                };
                let home = || async {
                    opened.clone()?;
                    self.read(trip, |link| link.home()).await
                };
                let typed = absolute(&typed, &trip.from, home).await?;
                trip.dir = typed.clone();
                trip.step = Step::Go(typed.clone());
                opened?;
                let dir = self.read(trip, |link| link.resolve(typed.clone())).await?;
                if windows { literal(&dir) } else { dir }
            }
            Step::Dir(dir) => dir,
            Step::Link(path) => {
                trip.dir = path.clone();
                if self.read(trip, |link| link.stat(path.clone())).await?.kind != Kind::Dir {
                    return Ok(None);
                }
                path
            }
            Step::Reveal(id, path) => {
                trip.dir = path.clone();
                let Some(kind) = self.read(trip, |link| present(link, path.clone())).await? else {
                    let uploading = self.transfers.get().and_then(Weak::upgrade);
                    if !uploading.is_some_and(|transfers| transfers.uploading(trip.connection, &path)) {
                        self.recents.remove(id).await;
                    }
                    return Err(Halt::Error(Text::new("error-file-not-found")));
                };
                let kind = match kind {
                    Kind::Symlink => match self.read(trip, |link| link.stat(path.clone())).await {
                        Ok(meta) => meta.kind,
                        Err(Halt::Void) => return Err(Halt::Void),
                        Err(Halt::Error(_)) => Kind::Symlink,
                    },
                    kind => kind,
                };
                match (kind, parent(&path)) {
                    (Kind::Dir, _) | (_, None) => path,
                    (_, Some(dir)) => dir,
                }
            }
        };
        trip.dir = dir.clone();
        let entries = self.read(trip, |link| link.list(dir.clone())).await?;
        Ok(Some((dir, entries)))
    }

    async fn read<T>(&self, trip: &Trip, op: impl for<'a> Fn(&'a dyn FilesLink) -> BoxFuture<'a, BResult<T>>) -> Result<T, Halt> {
        let mut retry = true;
        loop {
            let link = self.link(trip).await?;
            let result = op(&*link).await;
            self.with(trip, |_| ())?;
            match result {
                Err(e) if retry && dead(&e) => {
                    retry = false;
                    self.forget(trip, &link)?;
                }
                result => return result.map_err(|e| Halt::Error(error_text(&e))),
            }
        }
    }

    async fn change(self: &Arc<Self>, trip: &Trip, link: &Arc<dyn FilesLink>, change: Change) -> Result<Vec<FileMoveFailure>, AppError> {
        let failed = |e: BackendError| {
            if dead(&e) {
                let _ = self.forget(trip, link);
            }
            error_text(&e)
        };
        let plainly = |e| app_error(&failed(e));
        let allowed = match &change {
            _ if !link.windows() => true,
            Change::Make(path) => windows_target(path),
            Change::Rename(from, to) => windows_writable(from) && windows_target(to),
            Change::Remove(picked) => picked.iter().all(|(_, path, _)| windows_writable(path)),
            Change::Mode(_, _, picked) => picked.iter().all(|(_, path, _)| windows_writable(path)),
            Change::Move(..) => true,
        };
        if !allowed {
            return Err(plainly(invalid()));
        }
        match change {
            Change::Make(path) => link.make_dir(path).await.map_err(plainly).map(|()| Vec::new()),
            Change::Rename(from, to) => link.rename(from, to).await.map_err(plainly).map(|()| Vec::new()),
            Change::Remove(picked) => {
                for (name, path, tree) in picked {
                    link.remove(path, tree).await.map_err(|e| named("files-delete-failed", name, failed(e)))?;
                }
                Ok(Vec::new())
            }
            Change::Move(to, picked) => {
                let to = if link.windows() { native(&to).map_err(plainly)? } else { to };
                let to = absolute(&to, &trip.from, || link.home()).await.map_err(plainly)?;
                let to = link.resolve(to).await.map_err(plainly)?;
                if link.stat(to.clone()).await.map_err(plainly)?.kind != Kind::Dir {
                    return Err(app_error(&Text::new("files-move-not-folder")));
                }
                let from = link.resolve(trip.from.clone()).await.map_err(plainly)?;
                let picked: Vec<_> = picked.into_iter().map(|(row, name)| (join(&from, &name), row, name)).collect();
                let writable = |(path, _, name): &(String, String, String)| windows_writable(path) && windows_writable(&join(&to, name));
                if link.windows() && !picked.iter().all(writable) {
                    return Err(plainly(invalid()));
                }
                if let Some((_, _, name)) = picked.iter().find(|(path, ..)| *path == to || to.starts_with(&format!("{path}/"))) {
                    return Err(app_error(&Text::new("files-move-into-itself").arg("name", Arg::Str(name.clone()))));
                }
                if to == from {
                    return Ok(Vec::new());
                }
                let (lang, mut lost, mut failures) = (i18n::current(), None, Vec::new());
                for (path, row, name) in picked {
                    let (reason, unconfirmed) = match &lost {
                        Some(reason) => (Text::clone(reason), false),
                        None => match link.rename(path, join(&to, &name)).await {
                            Ok(()) => continue,
                            Err(e) if dead(&e) => (lost.insert(failed(e)).clone(), true),
                            Err(e) => (failed(e), false),
                        },
                    };
                    let id = if unconfirmed { "files-move-unconfirmed" } else { "files-move-failed" };
                    let text = line(id, name.clone(), reason).render(&lang);
                    failures.push(FileMoveFailure { row, name, text, unconfirmed });
                }
                self.changed(trip.connection, |id, browser| {
                    let initiator = id == trip.session && browser.epoch == trip.epoch && browser.path == trip.from;
                    !initiator && [trip.from.as_str(), &from, &to].contains(&browser.path.as_str())
                });
                Ok(failures)
            }
            Change::Mode(mask, bits, picked) => {
                for (name, path, kind) in picked {
                    let meta = link
                        .lstat(path.clone())
                        .await
                        .map_err(|e| named("files-mode-failed", name.clone(), failed(e)))?;
                    if meta.kind != kind {
                        return Err(app_error(&Text::new("files-list-changed")));
                    }
                    let old = meta
                        .mode
                        .ok_or_else(|| named("files-mode-failed", name.clone(), Text::new("files-mode-unknown")))?;
                    let new = old & !mask | bits;
                    if new == old {
                        continue;
                    }
                    let pinned = link
                        .set_mode(path.clone(), new)
                        .await
                        .map_err(|e| named("files-mode-failed", name.clone(), failed(e)))?;
                    if !pinned {
                        let now = link.lstat(path).await.map_err(|e| named("files-mode-failed", name.clone(), failed(e)))?;
                        if now.kind != kind || now.mode != Some(new) {
                            return Err(named("files-mode-failed", name, Text::new("files-mode-unconfirmed")));
                        }
                    }
                }
                Ok(Vec::new())
            }
        }
    }

    async fn relist(self: &Arc<Self>, trip: &Trip) {
        let (mark, sweep) = {
            let mut state = self.lock();
            state.touch(trip.connection);
            self.wake.notify_waiters();
            let shown = state
                .browsers
                .get_mut(&trip.session)
                .filter(|browser| browser.epoch == trip.epoch && browser.path == trip.from);
            let Some(browser) = shown else { return };
            (browser.mark(), browser.sweep(trip.session))
        };
        self.spawn(sweep.into_iter().collect());
        loop {
            let mut woken = pin!(self.wake.notified());
            woken.as_mut().enable();
            let waiting = self
                .lock()
                .browsers
                .get(&trip.session)
                .is_some_and(|browser| browser.stamp < mark && browser.path == trip.from && browser.current(trip) && matches!(browser.phase, Phase::Ready));
            if !waiting {
                return;
            }
            woken.await;
        }
    }

    fn forget(&self, trip: &Trip, link: &Arc<dyn FilesLink>) -> Result<(), Halt> {
        self.with(trip, |browser| drop(browser.link.take_if(|kept| Arc::ptr_eq(kept, link))))
    }

    async fn link(&self, trip: &Trip) -> Result<Arc<dyn FilesLink>, Halt> {
        if let Some(link) = self.with(trip, |browser| browser.link.clone())? {
            return Ok(link);
        }
        let opened = self.core.backend.open_files(trip.connection, trip.user, None).await;
        let link = opened.map_err(|e| Halt::Error(error_text(&e)))?;
        self.with(trip, |browser| {
            let route = link.route();
            if *browser.route.get_or_insert_with(|| route.clone()) != route {
                return Err(Halt::Error(Text::new("files-route-changed")));
            }
            browser.windows = link.windows();
            browser.link = Some(link.clone());
            Ok(link)
        })?
    }

    fn with<T>(&self, trip: &Trip, work: impl FnOnce(&mut Browser) -> T) -> Result<T, Halt> {
        let mut state = self.lock();
        let browser = state.browsers.get_mut(&trip.session).filter(|browser| browser.current(trip));
        browser.map(work).ok_or(Halt::Void)
    }
}

impl State {
    fn touch(&mut self, connection: Uuid) {
        for browser in self.browsers.values_mut().filter(|browser| browser.connection == connection) {
            browser.touched = browser.tick();
            browser.aheads.clear();
        }
    }
}

impl Step {
    fn folder(&self) -> Option<&str> {
        match self {
            Step::Dir(path) | Step::Link(path) => Some(path),
            _ => None,
        }
    }
}

impl Ahead {
    fn fresh(&self) -> bool {
        self.at.elapsed() < AHEAD
    }
}

impl Trip {
    fn entered(&self) -> Option<&str> {
        self.step.folder().filter(|path| self.user && *path != self.from)
    }

    fn behind(self, dir: String) -> Trip {
        Trip {
            user: false,
            sweep: true,
            from: dir,
            ..self
        }
    }

    fn opening(&self) -> Option<FilesOpening> {
        let (path, row) = match &self.step {
            _ if !self.user => return None,
            Step::Home => ("~", None),
            Step::Go(path) | Step::Reveal(_, path) => (path.as_str(), None),
            Step::Dir(path) | Step::Link(path) => {
                let inside = parent(path).is_some_and(|dir| dir == self.from);
                (path.as_str(), path.rsplit('/').next().filter(|_| inside))
            }
        };
        (path != self.from).then(|| FilesOpening {
            path: path.to_owned(),
            row: row.map(str::to_owned),
        })
    }
}

impl Browser {
    fn new(now: &Remote) -> Browser {
        Browser {
            connection: now.connection,
            connected: now.connected,
            epoch: now.epoch,
            listed: 0,
            visit: 0,
            cwd: now.cwd.clone(),
            ticket: 0,
            chase: None,
            held: false,
            clock: 0,
            stamp: 0,
            marked: 0,
            sweeping: None,
            opening: None,
            wanted: None,
            ahead: None,
            aheads: Vec::new(),
            touched: 0,
            link: None,
            route: None,
            windows: false,
            phase: Phase::Loading,
            path: String::new(),
            entries: Vec::new(),
            since: Vec::new(),
            order: Vec::new(),
            filter: String::new(),
            view: None,
            revision: 0,
        }
    }

    fn trip(&mut self, session: Uuid, step: Step, user: bool) -> Trip {
        self.ticket += 1;
        self.chase = None;
        Trip {
            ticket: Some(self.ticket),
            stamp: self.tick(),
            ..self.pass(session, step, user)
        }
    }

    fn pass(&self, session: Uuid, step: Step, user: bool) -> Trip {
        Trip {
            session,
            connection: self.connection,
            ticket: None,
            epoch: self.epoch,
            stamp: 0,
            user,
            sweep: false,
            step,
            from: self.path.clone(),
            dir: String::new(),
        }
    }

    fn renew(&mut self, session: Uuid) -> Option<Trip> {
        (matches!(self.phase, Phase::Ready) && self.listed != self.epoch).then(|| self.trip(session, Step::Dir(self.path.clone()), false))
    }

    fn follow(&mut self, session: Uuid, dir: String) -> Trip {
        let trip = self.trip(session, Step::Dir(dir.clone()), false);
        self.chase = Some(dir);
        trip
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn mark(&mut self) -> u64 {
        self.marked = self.tick();
        self.marked
    }

    fn sweep(&mut self, session: Uuid) -> Option<Trip> {
        let held = self.sweeping.as_ref().is_some_and(|trip| self.current(trip));
        let due = !held && self.connected && self.marked > self.stamp && matches!(self.phase, Phase::Ready) && self.listed == self.epoch;
        due.then(|| {
            let trip = Trip {
                ticket: Some(self.ticket),
                stamp: self.tick(),
                sweep: true,
                ..self.pass(session, Step::Dir(self.path.clone()), false)
            };
            self.sweeping = Some(trip.clone());
            trip
        })
    }

    fn want(&mut self, at: usize) {
        let step = self.step(at).ok().flatten();
        self.wanted = step.filter(|step| step.folder().is_some_and(|path| !self.reading(path)));
    }

    fn look_ahead(&mut self, session: Uuid) -> Option<(Trip, String, Route)> {
        if self.ahead.as_ref().is_some_and(|trip| self.current(trip)) {
            return None;
        }
        let step = self.wanted.take()?;
        let (dir, route) = (step.folder()?.to_owned(), self.route.clone()?);
        if self.aheads.iter().any(|ahead| ahead.listing.0 == dir && ahead.fresh()) {
            return None;
        }
        let trip = Trip {
            stamp: self.tick(),
            ..self.pass(session, step, false)
        };
        self.ahead = Some(trip.clone());
        Some((trip, dir, route))
    }

    fn reading(&self, path: &str) -> bool {
        let covers = |trip: &Trip| trip.step.folder() == Some(path) && trip.stamp > self.touched && self.current(trip);
        self.ahead.as_ref().is_some_and(covers)
    }

    fn keep(&mut self, listing: Listing, stamp: u64) {
        self.aheads.retain(|ahead| ahead.listing.0 != listing.0 && ahead.fresh());
        self.aheads.truncate(AHEAD_MAX - 1);
        let at = Instant::now();
        self.aheads.insert(0, Ahead { listing, stamp, at });
    }

    fn take(&mut self, path: &str) -> Option<Ahead> {
        let at = self.aheads.iter().position(|ahead| ahead.listing.0 == path && ahead.fresh())?;
        Some(self.aheads.remove(at))
    }

    fn current(&self, trip: &Trip) -> bool {
        trip.ticket.is_none_or(|ticket| ticket == self.ticket) && self.epoch == trip.epoch && self.connected && (!trip.sweep || self.path == trip.from)
    }

    fn older(&self, trip: &Trip, path: &str) -> bool {
        path == self.path && trip.stamp < self.stamp
    }

    fn show(&mut self, (path, entries): Listing, stamp: u64, view: &View) {
        let revision = self.revision + 1;
        let mut replaced = false;
        let since = {
            let listed = self.entries.iter().zip(&self.since).filter(|(entry, _)| path == self.path && entry.addressable);
            let known: HashMap<&str, (Kind, u64)> = listed.map(|(entry, &since)| (entry.name.as_str(), (entry.meta.kind, since))).collect();
            let since = entries.iter().map(|entry| match known.get(entry.name.as_str()) {
                Some(&(kind, since)) if entry.addressable && kind == entry.meta.kind => since,
                known => {
                    replaced |= entry.addressable && known.is_some();
                    revision
                }
            });
            since.collect()
        };
        self.visit += u64::from(replaced);
        self.move_to(path);
        self.stamp = stamp;
        (self.entries, self.since) = (entries, since);
        self.order = visible(&self.entries, view, &self.filter);
        self.view = Some(view.clone());
        self.phase = Phase::Ready;
        self.listed = self.epoch;
        self.revision = revision;
    }

    fn shows(&self, (path, entries): &Listing) -> bool {
        *path == self.path && matches!(self.phase, Phase::Ready) && self.listed == self.epoch && *entries == self.entries
    }

    fn failed(&self, path: &str) -> bool {
        path == self.path && matches!(self.phase, Phase::Failed(..))
    }

    fn fail(&mut self, path: String, text: Text, step: Step) {
        if path == self.path {
            self.visit += 1;
        }
        self.move_to(path);
        (self.entries, self.since, self.order) = (Vec::new(), Vec::new(), Vec::new());
        self.phase = Phase::Failed(text, step);
        self.revision += 1;
    }

    fn move_to(&mut self, path: String) {
        if path != self.path {
            self.filter.clear();
            self.path = path;
            self.visit += 1;
            self.marked = 0;
        }
    }

    fn arrange(&mut self, view: &View) {
        let order = visible(&self.entries, view, &self.filter);
        if order != self.order {
            self.order = order;
            self.revision += 1;
        }
        self.view = Some(view.clone());
    }

    fn at(&self, dir: &str) -> Result<(), AppError> {
        if dir == self.path && matches!(self.phase, Phase::Ready) && self.listed == self.epoch {
            Ok(())
        } else {
            Err(app_error(&Text::new("files-list-changed")))
        }
    }

    fn on(&self, dir: &str, visit: u64) -> Result<(), AppError> {
        self.at(dir)?;
        if visit == self.visit {
            Ok(())
        } else {
            Err(app_error(&Text::new("files-list-changed")))
        }
    }

    fn indexes(&self, ids: &[String]) -> Vec<u32> {
        if ids.is_empty() {
            return Vec::new();
        }
        let shown = self.shown();
        let mut indexes: Vec<_> = ids.iter().filter_map(|id| shown.get(id).map(|&at| at as u32)).collect();
        indexes.sort_unstable();
        indexes.dedup();
        indexes
    }

    fn shown(&self) -> HashMap<String, usize> {
        self.order.iter().enumerate().map(|(at, &i)| (row_id(i, &self.entries[i]), at)).collect()
    }

    fn pick(&self, shown: &HashMap<String, usize>, id: &str) -> Result<(&Entry, String), AppError> {
        let at = shown.get(id).ok_or_else(|| app_error(&Text::new("files-list-changed")))?;
        self.entry(*at)
    }

    fn entry(&self, at: usize) -> Result<(&Entry, String), AppError> {
        let entry = &self.entries[self.order[at]];
        if !entry.addressable {
            return Err(not_usable(entry));
        }
        Ok((entry, join(&self.path, &entry.name)))
    }

    fn position(&self, row: &str) -> Option<usize> {
        self.order.iter().position(|&i| {
            let entry = &self.entries[i];
            if entry.addressable { entry.name == row } else { row_id(i, entry) == row }
        })
    }

    fn step(&self, at: usize) -> Result<Option<Step>, AppError> {
        let (entry, path) = self.entry(at)?;
        match entry.meta.kind {
            Kind::Dir => Ok(Some(Step::Dir(path))),
            Kind::Symlink => Ok(Some(Step::Link(path))),
            Kind::File => Ok(None),
            Kind::Other => Err(not_usable(entry)),
        }
    }

    fn kept(&self, shown: &HashMap<String, usize>, revision: u64, id: &str) -> Result<(&Entry, String), AppError> {
        if shown.get(id).is_some_and(|&at| self.since[self.order[at]] > revision) {
            return Err(app_error(&Text::new("files-list-changed")));
        }
        self.pick(shown, id)
    }

    fn place(&self, dir: &str, visit: u64) -> Result<Place, AppError> {
        self.on(dir, visit)?;
        let route = self.route.clone().ok_or_else(|| app_error(&Text::new("files-list-changed")))?;
        Ok(Place {
            connection: self.connection,
            route,
            dir: self.path.clone(),
        })
    }

    fn writable(&self, dir: &str) -> bool {
        !self.windows || windows_writable(&join(dir, "-"))
    }

    fn fresh(&self, name: &str) -> Result<(), AppError> {
        if name.trim().is_empty() || name.contains(['/', '\0']) || name == "." || name == ".." {
            return Err(app_error(&Text::new("files-invalid-name")));
        }
        if self.entries.iter().any(|entry| entry.addressable && entry.name == name) {
            return Err(app_error(&Text::new("files-name-exists")));
        }
        Ok(())
    }

    fn up(&self) -> Option<Step> {
        parent(&self.path).map(Step::Dir)
    }

    fn snapshot(&self, follow: bool, view: View, lang: &str) -> FilesSnapshot {
        let (status, error) = match &self.phase {
            _ if !self.connected => (FilesStatus::Offline, None),
            Phase::Loading => (FilesStatus::Loading, None),
            Phase::Ready => (FilesStatus::Ready, None),
            Phase::Failed(text, _) => (FilesStatus::Failed, Some(text.render(lang))),
        };
        FilesSnapshot {
            revision: self.revision,
            status,
            path: self.path.clone(),
            total: self.entries.len() as u32,
            shown: self.order.len() as u32,
            error,
            follow,
            filter: self.filter.clone(),
            sort: view.sort,
            show_hidden: view.hidden,
            columns: columns(lang),
            visit: self.visit,
            actionable: self.connected && self.at(&self.path).is_ok(),
            windows: self.windows,
            opening: self
                .opening
                .clone()
                .filter(|(ticket, _)| self.connected && *ticket == self.ticket)
                .map(|(_, opening)| opening),
        }
    }
}

fn start(follow: bool, cwd: &Option<String>) -> Step {
    match cwd {
        Some(cwd) if follow => Step::Dir(cwd.clone()),
        _ => Step::Home,
    }
}

fn columns(lang: &str) -> Vec<ColumnDef> {
    COLUMNS
        .iter()
        .map(|&(id, title, width, min, priority, sortable)| ColumnDef {
            id: id.into(),
            title: title.map_or_else(String::new, |title| Text::new(title).render(lang)),
            default_width: width,
            min_width: min,
            priority,
            default_visible: true,
            sortable,
        })
        .collect()
}

fn parse(id: &str) -> Option<Uuid> {
    Uuid::parse_str(id).ok()
}

fn connected<'a>(state: &'a mut State, session: &str) -> Result<(Uuid, &'a mut Browser), AppError> {
    let found = parse(session).and_then(|id| Some((id, state.browsers.get_mut(&id)?)));
    let (id, browser) = found.ok_or_else(|| app_error(&Text::new("files-no-session")))?;
    if !browser.connected {
        return Err(app_error(&Text::new("files-not-connected")));
    }
    Ok((id, browser))
}

fn not_usable(entry: &Entry) -> AppError {
    app_error(&Text::new("files-not-usable").arg("name", Arg::Str(entry.name.clone())))
}

fn plain(entry: &Entry) -> Result<(), AppError> {
    match entry.meta.kind {
        Kind::File | Kind::Dir => Ok(()),
        _ => Err(app_error(&Text::new("files-mode-kind").arg("name", Arg::Str(entry.name.clone())))),
    }
}

fn line(id: &'static str, name: String, reason: Text) -> Text {
    Text::new(id)
        .arg("name", Arg::Str(name))
        .arg("reason", Arg::Str(reason.render(&i18n::current())))
}

fn named(id: &'static str, name: String, reason: Text) -> AppError {
    app_error(&line(id, name, reason))
}

async fn absolute<E, F: Future<Output = Result<String, E>>>(typed: &str, from: &str, home: impl FnOnce() -> F) -> Result<String, E> {
    Ok(if typed == "~" || typed.starts_with("~/") {
        let home = home().await?;
        match typed.strip_prefix("~/") {
            Some(rest) => join(&home, rest),
            None => home,
        }
    } else if typed.starts_with('/') {
        typed.to_owned()
    } else {
        join(from, typed)
    })
}

fn native(typed: &str) -> BResult<String> {
    windows_path(typed).ok_or_else(invalid)
}

fn invalid() -> BackendError {
    BackendError::File(FileError::Invalid("remote"))
}

fn halted(halt: Halt) -> AppError {
    match halt {
        Halt::Error(text) => app_error(&text),
        Halt::Void => app_error(&Text::new("files-not-connected")),
    }
}

fn present(link: &dyn FilesLink, path: String) -> BoxFuture<'_, BResult<Option<Kind>>> {
    Box::pin(async move {
        match link.lstat(path).await {
            Ok(meta) => Ok(Some(meta.kind)),
            Err(BackendError::File(FileError::Remote(SftpError::NotFound))) => Ok(None),
            Err(e) => Err(e),
        }
    })
}

fn dead(e: &BackendError) -> bool {
    matches!(e, BackendError::File(FileError::Remote(SftpError::Closed | SftpError::Timeout)))
}

pub(crate) fn parent(path: &str) -> Option<String> {
    let at = path.rfind('/').filter(|_| path != "/")?;
    Some(if at == 0 { "/".to_owned() } else { path[..at].to_owned() })
}

pub(crate) fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

fn literal(path: &str) -> String {
    match path.trim_end_matches('/') {
        "" => "/".to_owned(),
        path => path.to_owned(),
    }
}

fn arranged<'a>(state: &'a mut State, session: &str, view: &View) -> Option<&'a mut Browser> {
    let browser = state.browsers.get_mut(&parse(session)?)?;
    if browser.view.as_ref() != Some(view) {
        browser.arrange(view);
    }
    Some(browser)
}

fn visible(entries: &[Entry], view: &View, filter: &str) -> Vec<usize> {
    let needle = TextQuery::new(filter.trim());
    let shown = |entry: &Entry| (view.hidden || !entry.name.starts_with('.')) && needle.matches(&entry.name);
    let mut order: Vec<usize> = (0..entries.len()).filter(|&i| shown(&entries[i])).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&entries[a], &entries[b]);
        let column = || {
            let order = match view.sort.column.as_str() {
                "size" => size(a).cmp(&size(b)),
                "modified" => a.meta.modified.cmp(&b.meta.modified),
                _ => natural(&a.name, &b.name),
            };
            if view.sort.ascending { order } else { order.reverse() }
        };
        (b.meta.kind == Kind::Dir)
            .cmp(&(a.meta.kind == Kind::Dir))
            .then_with(column)
            .then_with(|| natural(&a.name, &b.name))
    });
    order
}

fn size(entry: &Entry) -> Option<u64> {
    entry.meta.size.filter(|_| entry.meta.kind == Kind::File)
}

fn row_id(index: usize, entry: &Entry) -> String {
    if entry.addressable { entry.name.clone() } else { format!("/{index}") }
}

fn row(index: usize, entry: &Entry, now: i64, tz: &TimeZone, lang: &str) -> FileRow {
    let kind = match entry.meta.kind {
        Kind::Dir => FileKind::Folder,
        Kind::File => FileKind::File,
        Kind::Symlink => FileKind::Link,
        Kind::Other => FileKind::Other,
    };
    let size = size(entry);
    let modified = entry.meta.modified.and_then(|seconds| i64::try_from(seconds).ok());
    FileRow {
        id: row_id(index, entry),
        name: entry.name.clone(),
        kind,
        usable: entry.addressable,
        size,
        size_text: match (kind, size) {
            (FileKind::Folder, _) => "—".into(),
            _ => size.map_or_else(String::new, format::bytes),
        },
        modified,
        modified_text: modified.map_or_else(String::new, |seconds| format::short_date_time_in(seconds, now, tz, lang)),
        mode_text: entry.meta.mode.map_or_else(String::new, |mode| mode_text(kind, mode)),
        owner: entry.owner.clone().unwrap_or_default(),
    }
}

fn mode_text(kind: FileKind, mode: u32) -> String {
    let kind = match kind {
        FileKind::Folder => 'd',
        FileKind::Link => 'l',
        FileKind::File => '-',
        FileKind::Other => '?',
    };
    let bits = "rwxrwxrwx".chars().enumerate().map(|(i, c)| if mode & (0o400 >> i) != 0 { c } else { '-' });
    std::iter::once(kind).chain(bits).collect()
}

#[cfg(test)]
mod tests;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_subject(names: Vec<String>) -> String {
    if names.len() == 1 {
        names.into_iter().next().unwrap()
    } else {
        i18n::label_count("ui-files-delete-count".into(), names.len() as u32)
    }
}

/// A path on a Windows host as Windows writes it.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn windows_path_text(path: String) -> String {
    shown_path(&path)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_filter_shown(filtering: bool, filter: String) -> bool {
    filtering || !filter.is_empty()
}

#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MoveReport {
    pub error: String,
    pub retry: Vec<String>,
    pub subject: Option<String>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn move_report(failures: Vec<FileMoveFailure>) -> MoveReport {
    let error = failures.iter().map(|f| f.text.as_str()).collect::<Vec<_>>().join("\n");
    let (retry, names): (Vec<_>, Vec<_>) = failures.into_iter().filter(|f| !f.unconfirmed).map(|f| (f.row, f.name)).unzip();
    MoveReport {
        error,
        retry,
        subject: (!names.is_empty()).then(|| file_subject(names)),
    }
}
