//! Local copies for remote editing. Capture the base before download to avoid treating a
//! later server version as the one downloaded. Keep the original route. Without a base,
//! require a conflict decision before replacing a file.
//! An explicit overwrite covers one attempt only and bypasses the base check.
//!
//! Serialize scans. Inspect regular, non-link copies outside the queue lock. Register under
//! that lock with shutdown admission. Wait for a running upload and any base reread before
//! replacing its row. Hand the part to its successor because discarding it would compete
//! for the same target. Only the current upload can mark an edit sent and refresh its base.
//! At shutdown remove only sent copies still matching the last observed local metadata.
//!
//! shortcut: remote modification times compare in seconds, so another writer that leaves the file at
//! the same size within the same second goes unnoticed; tighten once SFTP gives finer times or
//! contents are compared.
//!
//! shortcut: a change by someone else between the check before the rename and the rename, or between
//! the end of an upload and the read of the new base (when the size read is the same), goes
//! unnoticed; drop the second once core reports the version it published.
//!
//! shortcut: a stopped upload row that had in fact renamed its file is not recorded as done, so the
//! base is not read again and the next row asks once more, record the version core published when
//! it can report one for a stopped upload.
//!
//! shortcut: holding still for 1 s is a quiet period: an editor that pauses more than 1 s while
//! writing uploads the incomplete content first and the whole file again once written; replace it
//! once a reliable "save finished" signal exists.
//!
//! shortcut: every open makes a new copy; no copy is deleted while the app runs; the empty directory
//! an open that failed leaves is not cleaned up, reuse a copy and clean up while running once users
//! open many files or keep the app running for long.
//!
//! shortcut: at quit, what an editor that still has the copy open saves between the comparison and
//! the removal is lost, and what it saves after the removal cannot be stored; keep the copy instead
//! once it can be known whether an editor still has it open.
//!
//! shortcut: a copy takes the remote file's permissions (the download rule), so the copy of a
//! read-only remote file is read-only too, make copies writable when users need to edit read-only
//! remote files.

use super::{
    ConflictChoice, ConflictPolicy, Effects, Fate, File, Inner, Item, Row, State, TransferAlert, TransferState, download_relative, folder, refused, shown,
};
use crate::app::{AppError, failed};
use crate::backend::{Backend, BackendError};
use crate::i18n::{Arg, Text};
use crate::prompts::sanitize;
use crate::sessions::Working;
use rokan_core::ssh::{Direction, Kind, Route};
use rokan_core::vault::open::random_uuid;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic};
use std::time::Duration;
use tokio::time::{Instant, sleep_until};
use uuid::Uuid;

pub(super) const QUIET: Duration = Duration::from_secs(1);
const WATCH: Duration = Duration::from_secs(1);
const ALERT: usize = 200;

type Value = (u64, Option<u64>, u32);

pub(super) struct Edit {
    number: u64,
    connection: Uuid,
    route: Route,
    remote: String,
    name: String,
    local: PathBuf,
    base: Option<(u64, u64)>,
    seen: Value,
    candidate: Option<(Value, Instant)>,
    row: Option<u64>,
    rereading: bool,
    sent: bool,
}

pub(super) struct Reread {
    number: u64,
    connection: Uuid,
    route: Route,
    remote: String,
    size: Option<u64>,
    _working: Working,
}

impl Inner {
    pub(super) async fn copy(self: &Arc<Self>, session: String, dir: String, visit: u64, row: String) -> Result<(u64, Edit), AppError> {
        let backend = &self.core.backend;
        let (place, sources) = self.files.sources(&session, &dir, visit, &[row]).await?;
        let source = &sources[0];
        if source.folder {
            return Err(refused("error-file-not-a-file"));
        }
        if !download_relative(&source.name, cfg!(windows)) {
            return Err(refused("error-file-invalid"));
        }
        let link = backend.open_files(place.connection, false, None).await.map_err(|e| failed(&e))?;
        if link.route() != place.route {
            return Err(refused("files-route-changed"));
        }
        let meta = link.stat(source.path.clone()).await.map_err(|e| failed(&e))?;
        let edits = backend.edits_dir();
        backend.make_local_dir(edits.clone()).await.map_err(|e| failed(&e))?;
        let id = random_uuid().map_err(|_| failed(&BackendError::Unavailable))?;
        let dir = edits.join(&id.simple().to_string()[..16]);
        backend.make_local_dir(dir.clone()).await.map_err(|e| failed(&e))?;
        let edit = Edit {
            number: 0,
            connection: place.connection,
            route: place.route.clone(),
            remote: source.path.clone(),
            name: source.name.clone(),
            local: dir.join(&source.name),
            base: meta.size.zip(meta.modified),
            seen: (0, None, 0),
            candidate: None,
            row: None,
            rereading: false,
            sent: false,
        };
        let row = self
            .promise(place, sources, edit.local.clone(), shown(&dir, &backend.home(), std::path::MAIN_SEPARATOR))
            .await?;
        Ok((row, edit))
    }

    pub(super) async fn register(&self, mut edit: Edit) -> Result<String, AppError> {
        let entry = self.core.backend.local_entry(edit.local.clone()).await.map_err(|e| failed(&e))?;
        if entry.kind != Kind::File || entry.link {
            return Err(refused("error-file-not-a-file"));
        }
        let path = edit.local.to_string_lossy().into_owned();
        let mut state = self.lock();
        self.core.admit()?;
        state.serial += 1;
        (edit.number, edit.seen, edit.sent) = (state.serial, (entry.size, entry.modified, entry.nanos), true);
        state.edits.push(edit);
        Ok(path)
    }

    pub(super) async fn check(self: &Arc<Self>) {
        let _round = self.checking.lock().await;
        let home = self.core.backend.home();
        let count = self.lock().edits.len();
        for at in 0..count {
            let Some(local) = self.lock().edits.get(at).map(|edit| edit.local.clone()) else {
                break;
            };
            let value = value(&*self.core.backend, local).await;
            let ready = {
                let mut state = self.lock();
                let Some(edit) = state.edits.get_mut(at) else { break };
                edit.ready(value, Instant::now()).map(|value| (value, edit.connection, edit.item(value, &home)))
            };
            let Some((value, connection, item)) = ready else { continue };
            let host = self.host(connection).await;
            let fx = self.back(&mut self.lock(), at, value, item, &host);
            self.apply(fx);
        }
    }

    fn back(&self, state: &mut State, at: usize, value: Value, item: Item, host: &str) -> Effects {
        let Some(edit) = state.edits.get(at).filter(|edit| !edit.rereading) else {
            return Effects::default();
        };
        let (current, connection, route) = (edit.row, edit.connection, edit.route.clone());
        let stale = current
            .and_then(|id| state.find(id))
            .filter(|&row| !matches!(state.rows[row].files[0].fate, Fate::Done));
        if current.is_some_and(|id| state.attempts.values().any(|attempt| attempt.row == id)) {
            if let Some(at) = stale {
                self.hold(state, at);
            }
            return Effects::default();
        }
        let Ok(added) = self.push(state, connection, &route, host, Direction::Upload, vec![item]) else {
            return Effects::default();
        };
        let edit = &mut state.edits[at];
        (edit.row, edit.seen, edit.sent) = (Some(added[0]), value, false);
        let mut gone: Vec<Row> = stale.map(|row| state.rows.remove(row)).into_iter().collect();
        if let (Some(old), Some(next)) = (gone.first_mut(), state.rows.last_mut()) {
            next.files[0].left = old.files[0].left.take();
        }
        self.close(state, gone)
    }

    pub(super) fn reread(&self, state: &mut State, at: usize, index: usize) -> Option<Reread> {
        let row = &state.rows[at];
        let file = &row.files[index];
        let number = row.edit.filter(|_| matches!(file.fate, Fate::Done))?;
        let edit = state.edits.iter_mut().find(|edit| edit.number == number && edit.row == Some(row.id))?;
        (edit.rereading, edit.sent) = (true, true);
        Some(Reread {
            number,
            connection: edit.connection,
            route: edit.route.clone(),
            remote: edit.remote.clone(),
            size: file.amount.size,
            _working: self.core.busy.start(),
        })
    }

    pub(super) async fn rebase(&self, reread: Reread) {
        let base = async {
            let link = self.core.backend.open_files(reread.connection, false, Some(reread.route.clone())).await.ok()?;
            let meta = link.stat(reread.remote.clone()).await.ok()?;
            Some((meta.size.filter(|size| Some(*size) == reread.size)?, meta.modified?))
        }
        .await;
        let mut state = self.lock();
        if let Some(edit) = state.edits.iter_mut().find(|edit| edit.number == reread.number) {
            (edit.base, edit.rereading) = (base, false);
        }
    }

    pub(super) async fn check_edits(self: &Arc<Self>) {
        let inner = self.clone();
        let _ = self
            .core
            .exec(async move {
                inner.check().await;
                Ok(())
            })
            .await;
    }

    pub(super) fn watch(self: &Arc<Self>) {
        if self.watching.swap(true, atomic::Ordering::SeqCst) {
            return;
        }
        let (inner, mut next) = (Arc::downgrade(self), Instant::now() + WATCH);
        self.core.runtime.spawn(async move {
            loop {
                sleep_until(next).await;
                let Some(inner) = inner.upgrade().filter(|inner| inner.core.admit().is_ok()) else {
                    break;
                };
                inner.check_edits().await;
                next = Instant::now() + WATCH;
            }
        });
    }

    pub(super) fn clean(&self, edits: Vec<Edit>) {
        if edits.is_empty() {
            return;
        }
        let (backend, working) = (self.core.backend.clone(), self.core.busy.start());
        drop(self.core.spawn(async move {
            for edit in edits {
                if value(&*backend, edit.local.clone()).await == Some(edit.seen) {
                    let _ = backend.remove_local(edit.local.clone()).await;
                    let _ = backend.remove_local(edit.local.with_file_name("")).await;
                }
            }
            drop(working);
        }));
    }
}

impl Row {
    pub(super) fn alert(&self, lang: &str) -> Option<TransferAlert> {
        self.edit?;
        let name = || Arg::Str(sanitize(&self.name, false, ALERT));
        let (kind, serial, body) = match self.files.iter().find_map(File::conflict) {
            Some(conflict) => ("asked", conflict.id, Text::new("transfer-edit-changed").arg("name", name())),
            None if self.state() == TransferState::Failed => (
                "failed",
                self.entered,
                Text::new("transfer-edit-failed").arg("name", name()).arg(
                    "reason",
                    Arg::Str(sanitize(&self.failure(lang).map(|text| text.render(lang)).unwrap_or_default(), false, ALERT)),
                ),
            ),
            None => return None,
        };
        Some(TransferAlert {
            id: format!("edit-{kind}-{}", self.id),
            serial,
            title: self.host.clone(),
            body: body.render(lang),
        })
    }
}

impl State {
    pub(super) fn terms(&self, at: usize, index: usize, policy: ConflictPolicy) -> (bool, Option<(u64, u64)>) {
        let row = &self.rows[at];
        let Some(number) = row.edit else {
            return (row.decision(index, policy) == ConflictPolicy::Overwrite, None);
        };
        if row.files[index].answer == Some(ConflictChoice::Overwrite) {
            return (true, None);
        }
        let base = self.edits.iter().find(|edit| edit.number == number).and_then(|edit| edit.base);
        (base.is_some(), base)
    }
}

async fn value(backend: &dyn Backend, local: PathBuf) -> Option<Value> {
    let entry = backend.local_entry(local).await.ok()?;
    (entry.kind == Kind::File && !entry.link).then_some((entry.size, entry.modified, entry.nanos))
}

impl Edit {
    pub(super) fn sent(&self) -> bool {
        self.sent
    }

    fn ready(&mut self, read: Option<Value>, now: Instant) -> Option<Value> {
        let Some(value) = read.filter(|value| *value != self.seen) else {
            self.candidate = None;
            return None;
        };
        match self.candidate {
            Some((candidate, since)) if candidate == value => (now.duration_since(since) >= QUIET).then_some(value),
            _ => {
                self.candidate = Some((value, now));
                None
            }
        }
    }

    fn item(&self, value: Value, home: &Path) -> Item {
        Item {
            name: self.name.clone(),
            folder: false,
            local: self.local.clone(),
            remote: self.remote.clone(),
            size: Some(value.0),
            from: shown(&self.local.with_file_name(""), home, std::path::MAIN_SEPARATOR),
            to: folder(self.remote.rsplit_once('/').map_or("", |(dir, _)| dir), '/'),
            image: None,
            promised: false,
            edit: Some(self.number),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Env, HOME, TIME, asked, env, failure, finish, links, named, refused_file, started};
    use super::super::{ConflictChoice, ConflictPolicy, TransferAlert, TransferDirection, TransferRow, TransferState};
    use super::QUIET;
    use crate::app::{AppError, failed};
    use crate::backend::mock::{MockTransfer, method};
    use crate::backend::{Backend, BackendError, LocalEntry};
    use crate::i18n::{Arg, Text};
    use crate::testing::Recorder;
    use rokan_core::ssh::{Direction, Entry, FileError, Kind, Metadata, SftpError};
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::task::JoinHandle;

    const BASE: Option<(u64, u64)> = Some((20, TIME));

    fn copy(size: u64, modified: u64) -> LocalEntry {
        LocalEntry {
            kind: Kind::File,
            link: false,
            size,
            modified: Some(modified),
            nanos: 0,
        }
    }

    fn denied() -> BackendError {
        BackendError::File(FileError::Remote(SftpError::PermissionDenied))
    }

    fn last(env: &Env) -> Arc<MockTransfer> {
        links(env).last().unwrap().clone()
    }

    fn uploads(env: &Env) -> usize {
        links(env).iter().filter(|link| link.request.direction == Direction::Upload).count()
    }

    fn edit_rows(env: &Env) -> Vec<TransferRow> {
        let rows = env.transfers.state().rows.into_iter();
        rows.filter(|row| row.direction == TransferDirection::Upload && row.name == "b.txt").collect()
    }

    async fn opening(env: &Env, row: &str) -> (JoinHandle<Result<String, AppError>>, Arc<MockTransfer>) {
        let (rows, started) = (env.transfers.state().rows.len(), links(env).len());
        let (transfers, session, visit, row) = (env.transfers.clone(), env.session.clone(), env.visit(), row.to_owned());
        let task = tokio::spawn(async move { transfers.edit(session, HOME.into(), visit, row).await });
        let queued = |_: &Recorder| env.transfers.state().rows.len() > rows;
        tokio::time::timeout(Duration::from_secs(10), env.rec.until(queued))
            .await
            .expect("the download was queued");
        env.settle().await;
        assert_eq!(links(env).len(), started + 1);
        (task, links(env)[started].clone())
    }

    async fn opened(task: JoinHandle<Result<String, AppError>>) -> Result<String, AppError> {
        tokio::time::timeout(Duration::from_secs(10), task).await.expect("the edit returned").unwrap()
    }

    async fn open(env: &Env, row: &str) -> String {
        let (task, link) = opening(env, row).await;
        env.mock.set_local(link.request.local.clone(), copy(20, TIME));
        finish(&link, Ok(()));
        let path = opened(task).await.unwrap();
        env.settle().await;
        path
    }

    async fn save(env: &Env, path: &str, entry: LocalEntry) {
        env.mock.set_local(path.into(), entry);
        env.transfers.check_edits().await;
        tokio::time::advance(QUIET).await;
        env.transfers.check_edits().await;
        env.settle().await;
    }

    async fn quiet_rounds(env: &Env) {
        for _ in 0..3 {
            env.transfers.check_edits().await;
            tokio::time::advance(QUIET).await;
        }
        env.settle().await;
    }

    async fn undated(env: &Env) {
        let meta = Metadata {
            kind: Kind::File,
            size: Some(20),
            modified: None,
            mode: Some(0o644),
            ids: None,
        };
        let entry = Entry {
            name: "nt.txt".into(),
            addressable: true,
            meta,
            owner: None,
        };
        env.mock.remote(env.connection).put_raw(HOME, entry);
        env.app.files().refresh(env.session.clone()).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn edited_files_keep_their_own_directory_and_remote_name() {
        for name in ["b.txt", "lf"] {
            let env = env().await;
            let path = open(&env, name).await;
            let remote = format!("{HOME}/{name}");
            let download = &links(&env)[0].request;
            assert_eq!((download.direction, &download.remote), (Direction::Download, &remote), "{name}");
            assert_eq!(download.local, PathBuf::from(&path), "{name}");
            assert_eq!(env.transfers.state().rows[0].state, TransferState::Done, "{name}");
            let dir = Path::new(&path).parent().unwrap();
            assert_eq!(
                (dir.parent(), Path::new(&path).file_name()),
                (Some(Path::new("/mock/edits")), Some(OsStr::new(name))),
                "{name}"
            );
            if name == "lf" {
                save(&env, &path, copy(30, TIME + 1)).await;
                let back = last(&env);
                assert_eq!(
                    (back.request.direction, &back.request.remote, back.request.expect),
                    (Direction::Upload, &remote, BASE),
                    "{name}"
                );
            } else {
                let recent = env.mock.recent_paths().await.unwrap();
                assert_eq!(recent.iter().map(|r| (r.folder, &r.path)).collect::<Vec<_>>(), [(false, &remote)], "{name}");
                let again = open(&env, name).await;
                assert_ne!(Path::new(&again).parent().unwrap(), dir, "{name}");
            }
        }
    }

    #[cfg(windows)]
    #[tokio::test(start_paused = true)]
    async fn edit_copy_rejects_superscript_devices() {
        let env = env().await;
        let names = ["COM¹.txt", "com²", "COM³", "LPT¹", "lpt².log", "LPT³"];
        let remote = env.mock.remote(env.connection);
        for name in names {
            remote.put_file(&format!("{HOME}/{name}"), 10, TIME, 0o644);
        }
        env.app.files().refresh(env.session.clone()).await.unwrap();
        for name in names {
            assert_eq!(
                env.transfers.edit(env.session.clone(), HOME.into(), env.visit(), name.into()).await,
                failure("error-file-invalid")
            );
        }
        assert!(env.mock.local_dirs().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn opening_refuses_what_cannot_be_edited() {
        let env = env().await;
        let edit = |row: &str, visit: u64| env.transfers.edit(env.session.clone(), HOME.into(), visit, row.into());
        assert_eq!(edit("sub", env.visit()).await, failure("error-file-not-a-file"));
        assert_eq!(edit("sp", env.visit()).await, named("files-special", "sp"));
        assert_eq!(edit("ld", env.visit()).await, named("transfer-folder-link", "ld"));
        let (files, old) = (env.app.files(), env.visit());
        files.go(env.session.clone(), format!("{HOME}/sub")).await.unwrap();
        files.go(env.session.clone(), HOME.into()).await.unwrap();
        env.listed_anew(old).await;
        assert_eq!(edit("b.txt", old).await, failure("files-list-changed"));
        env.mock.fail_next(method::OPEN_FILES, BackendError::Unavailable);
        assert_eq!(edit("b.txt", env.visit()).await, Err(failed(&BackendError::Unavailable)));
        env.mock.fail_next(method::FILES_STAT, denied());
        assert_eq!(edit("b.txt", env.visit()).await, Err(failed(&denied())));
        env.settle().await;
        assert!(env.transfers.state().rows.is_empty() && links(&env).is_empty());
        assert!(env.mock.local_dirs().is_empty());

        let (task, link) = opening(&env, "b.txt").await;
        finish(&link, refused_file());
        assert_eq!(opened(task).await, failure("error-file-permission"));
        env.settle().await;
        assert!(env.transfers.state().rows.is_empty());
        let failed_copy = link.request.local.clone();

        let (task, link) = opening(&env, "b.txt").await;
        env.transfers.remove(env.transfers.state().rows[0].id.clone());
        assert_eq!(opened(task).await, failure("transfer-edit-stopped"));
        for local in [failed_copy, link.request.local.clone()] {
            save(&env, local.to_str().unwrap(), copy(30, TIME)).await;
        }
        quiet_rounds(&env).await;
        assert_eq!(uploads(&env), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_saved_change_is_uploaded_once_it_is_quiet() {
        let env = env().await;
        let path = open(&env, "b.txt").await;
        quiet_rounds(&env).await;
        assert_eq!(uploads(&env), 0);

        env.mock.set_local(path.clone().into(), copy(30, TIME));
        env.transfers.check_edits().await;
        env.settle().await;
        assert_eq!(uploads(&env), 0);
        env.transfers.check_edits().await;
        env.settle().await;
        assert_eq!(uploads(&env), 0);
        tokio::time::advance(QUIET).await;
        env.transfers.check_edits().await;
        env.settle().await;
        assert_eq!(uploads(&env), 1);
        let back = last(&env);
        assert_eq!(
            (back.request.direction, back.request.local.as_path(), back.request.remote.as_str()),
            (Direction::Upload, Path::new(&path), "/home/mock/b.txt")
        );
        assert_eq!(edit_rows(&env).len(), 1);
        quiet_rounds(&env).await;
        assert_eq!((uploads(&env), edit_rows(&env).len()), (1, 1));
        env.finish(&back, Ok(())).await;

        let half = QUIET / 2;
        env.mock.set_local(path.clone().into(), copy(40, TIME));
        env.transfers.check_edits().await;
        tokio::time::advance(half).await;
        env.mock.set_local(path.clone().into(), copy(41, TIME));
        env.transfers.check_edits().await;
        tokio::time::advance(half).await;
        env.transfers.check_edits().await;
        env.settle().await;
        assert_eq!(uploads(&env), 1);
        tokio::time::advance(half).await;
        env.transfers.check_edits().await;
        env.settle().await;
        assert_eq!(uploads(&env), 2);
        env.finish(&last(&env), Ok(())).await;

        save(&env, &path, copy(41, TIME + 1)).await;
        assert_eq!(uploads(&env), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_save_within_the_same_second_is_noticed() {
        let env = env().await;
        let (task, link) = opening(&env, "b.txt").await;
        env.mock.set_local(link.request.local.clone(), LocalEntry { nanos: 100, ..copy(20, TIME) });
        finish(&link, Ok(()));
        let path = opened(task).await.unwrap();
        quiet_rounds(&env).await;
        assert_eq!(uploads(&env), 0);
        save(&env, &path, LocalEntry { nanos: 200, ..copy(20, TIME) }).await;
        assert_eq!(uploads(&env), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_unreadable_local_copy_uploads_nothing() {
        let env = env().await;
        let path = open(&env, "b.txt").await;
        let link = LocalEntry {
            link: true,
            ..copy(30, TIME + 1)
        };
        save(&env, &path, link).await;
        quiet_rounds(&env).await;
        assert_eq!(uploads(&env), 0);
        env.mock.remove_local(PathBuf::from(&path)).await.unwrap();
        quiet_rounds(&env).await;
        assert_eq!(uploads(&env), 0);
        save(&env, &path, copy(40, TIME + 2)).await;
        assert_eq!(uploads(&env), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_upload_back_expects_the_base_on_every_attempt() {
        let env = env().await;
        env.set_conflict(ConflictPolicy::Overwrite).await;
        let path = open(&env, "b.txt").await;
        save(&env, &path, copy(30, TIME + 1)).await;
        let first = last(&env);
        assert_eq!(
            (first.request.direction, first.request.overwrite, first.request.expect),
            (Direction::Upload, true, BASE)
        );
        env.finish(&first, refused_file()).await;
        let id = edit_rows(&env)[0].id.clone();
        assert_eq!(edit_rows(&env)[0].state, TransferState::Failed);
        env.transfers.retry(id.clone()).unwrap();
        env.settle().await;
        let retried = last(&env);
        assert_ne!(retried.request.id, first.request.id);
        assert_eq!((retried.request.overwrite, retried.request.expect), (true, BASE));

        env.transfers.pause(id.clone());
        env.settle().await;
        env.transfers.resume(id);
        env.settle().await;
        let resumed = last(&env);
        assert_ne!(resumed.request.id, retried.request.id);
        assert_eq!((resumed.request.overwrite, resumed.request.expect), (true, BASE));
    }

    #[tokio::test(start_paused = true)]
    async fn without_a_base_nothing_is_overwritten_unasked() {
        let env = env().await;
        undated(&env).await;
        let path = open(&env, "nt.txt").await;
        for (policy, size) in [(ConflictPolicy::Overwrite, 30), (ConflictPolicy::Skip, 31)] {
            env.set_conflict(policy).await;
            save(&env, &path, copy(size, TIME)).await;
            let back = last(&env);
            assert_eq!(
                (back.request.direction, back.request.overwrite, back.request.expect),
                (Direction::Upload, false, None)
            );
            assert!(asked(&env, &back).await.changed);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_covers_one_attempt() {
        let env = env().await;
        undated(&env).await;
        for (row, base) in [("b.txt", BASE), ("nt.txt", None)] {
            let unasked = (base.is_some(), base);
            let path = open(&env, row).await;
            save(&env, &path, copy(30, TIME + 1)).await;
            let conflict = asked(&env, &last(&env)).await;
            env.transfers.resolve(conflict.id, ConflictChoice::Overwrite, false).unwrap();
            env.settle().await;
            let answered = last(&env);
            assert_eq!((answered.request.overwrite, answered.request.expect), (true, None));
            env.finish(&answered, refused_file()).await;
            env.transfers.retry(conflict.transfer.clone()).unwrap();
            env.settle().await;
            let retried = last(&env);
            assert_eq!((retried.request.overwrite, retried.request.expect), unasked);

            let conflict = asked(&env, &retried).await;
            env.transfers.resolve(conflict.id, ConflictChoice::Skip, false).unwrap();
            env.settle().await;
            let skipped = env.transfers.state().rows.into_iter().find(|shown| shown.id == conflict.transfer).unwrap();
            assert_eq!(skipped.state, TransferState::Done);
            save(&env, &path, copy(31, TIME + 2)).await;
            let again = last(&env);
            assert_eq!((again.request.overwrite, again.request.expect), unasked);

            let conflict = asked(&env, &again).await;
            env.transfers.resolve(conflict.id, ConflictChoice::Overwrite, true).unwrap();
            env.settle().await;
            let all = last(&env);
            assert_eq!((all.request.overwrite, all.request.expect), (true, None));
            let conflict = asked(&env, &all).await;
            env.transfers.remove(conflict.transfer);
            env.settle().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_base_follows_each_upload() {
        let env = env().await;
        let remote = env.mock.remote(env.connection);
        let path = open(&env, "b.txt").await;
        save(&env, &path, copy(30, TIME + 1)).await;
        let first = last(&env);
        assert_eq!(first.request.expect, BASE);
        remote.put_file("/home/mock/b.txt", 30, TIME + 50, 0o644);
        env.finish(&first, Ok(())).await;
        save(&env, &path, copy(31, TIME + 2)).await;
        let second = last(&env);
        assert_eq!((second.request.overwrite, second.request.expect), (true, Some((30, TIME + 50))));

        remote.put_file("/home/mock/b.txt", 31, TIME + 60, 0o644);
        let reading = env.mock.gate(method::FILES_STAT, env.calls_of(method::FILES_STAT) + 1);
        finish(&second, Ok(()));
        reading.entered().await;
        env.mock.set_local(path.clone().into(), copy(32, TIME + 3));
        env.transfers.check_edits().await;
        tokio::time::advance(QUIET).await;
        env.transfers.check_edits().await;
        assert_eq!(edit_rows(&env).len(), 2);
        reading.release();
        env.settle().await;
        env.transfers.check_edits().await;
        env.settle().await;
        assert_eq!(edit_rows(&env).len(), 3);
        let third = last(&env);
        assert_eq!((third.request.overwrite, third.request.expect), (true, Some((31, TIME + 60))));
        env.finish(&third, Ok(())).await;

        for case in 0..3u64 {
            let path = open(&env, "b.txt").await;
            save(&env, &path, copy(40 + case, TIME)).await;
            let back = last(&env);
            assert_eq!(back.request.direction, Direction::Upload);
            remote.put_file("/home/mock/b.txt", 40 + case, TIME + 100 + case, 0o644);
            match case {
                0 => env.mock.fail_next(method::FILES_STAT, denied()),
                1 => remote.put_file("/home/mock/b.txt", 999, TIME + 100, 0o644),
                _ => remote.set_route(1),
            }
            env.finish(&back, Ok(())).await;
            save(&env, &path, copy(50 + case, TIME)).await;
            let next = last(&env);
            assert_eq!(
                (next.request.direction, next.request.overwrite, next.request.expect),
                (Direction::Upload, false, None)
            );
            env.finish(&next, Ok(())).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_newer_save_replaces_an_unfinished_upload() {
        use TransferState::{Done, Failed, Queued, Waiting};
        let env = env().await;
        let path = open(&env, "b.txt").await;
        env.set_parallel(1).await;
        env.upload(&["/l/a.bin"], None).await.unwrap();
        let busy = last(&env);
        save(&env, &path, copy(30, TIME + 1)).await;
        let queued = edit_rows(&env);
        assert_eq!((queued.len(), queued[0].state), (1, Queued));
        save(&env, &path, copy(31, TIME + 2)).await;
        let now = edit_rows(&env);
        assert_eq!((now.len(), now[0].state), (1, Queued));
        assert_ne!(now[0].id, queued[0].id);

        env.finish(&busy, Ok(())).await;
        env.finish(&last(&env), refused_file()).await;
        let failed = edit_rows(&env);
        assert_eq!((failed.len(), failed[0].id.clone(), failed[0].state), (1, now[0].id.clone(), Failed));
        save(&env, &path, copy(32, TIME + 3)).await;
        let next = edit_rows(&env);
        assert_eq!(next.len(), 1);
        assert_ne!(next[0].id, failed[0].id);

        asked(&env, &last(&env)).await;
        assert_eq!(edit_rows(&env)[0].state, Waiting);
        save(&env, &path, copy(33, TIME + 4)).await;
        let after = edit_rows(&env);
        assert_eq!(after.len(), 1);
        assert_ne!(after[0].id, next[0].id);
        assert!(env.transfers.state().conflicts.is_empty());

        env.finish(&last(&env), Ok(())).await;
        save(&env, &path, copy(34, TIME + 5)).await;
        let both = edit_rows(&env);
        assert_eq!(both.len(), 2);
        assert!(both.iter().any(|row| row.id == after[0].id && row.state == Done), "{both:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_replacement_upload_inherits_the_part_until_removal() {
        for (name, failed) in [("failed", true), ("in progress", false)] {
            let env = env().await;
            let path = open(&env, "b.txt").await;
            save(&env, &path, copy(30, TIME + 1)).await;
            let first = last(&env);
            let old = edit_rows(&env)[0].id.clone();
            first.emit(started(30, 0, None));
            if failed {
                env.finish(&first, refused_file()).await;
                assert_eq!(edit_rows(&env)[0].state, TransferState::Failed, "{name}");
            } else {
                first.set_progress(10, 30);
            }
            save(&env, &path, copy(31, TIME + 2)).await;
            if !failed {
                for _ in 0..3 {
                    if edit_rows(&env).iter().any(|row| row.id != old) {
                        break;
                    }
                    env.transfers.check_edits().await;
                    env.settle().await;
                }
                assert_eq!(first.stops(), [true], "{name}");
            }
            assert!(env.mock.discards().is_empty(), "{name}: {:?}", env.mock.discards());
            let rows = edit_rows(&env);
            assert_eq!(rows.len(), 1, "{name}: {rows:?}");
            assert_ne!(rows[0].id, old, "{name}");
            if !failed {
                let next = last(&env);
                assert_ne!(next.request.id, first.request.id, "{name}");
                assert_eq!(
                    (next.request.direction, next.request.local.clone()),
                    (Direction::Upload, PathBuf::from(&path)),
                    "{name}"
                );
            }
            env.transfers.remove(rows[0].id.clone());
            env.settle().await;
            assert_eq!(env.mock.discards(), std::slice::from_ref(&first.request), "{name}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_running_upload_is_stopped_before_the_next() {
        let env = env().await;
        let path = open(&env, "b.txt").await;
        save(&env, &path, copy(30, TIME + 1)).await;
        let running = last(&env);
        let first = edit_rows(&env)[0].id.clone();
        let stopping = env.mock.gate(method::STOP_TRANSFER, env.calls_of(method::STOP_TRANSFER) + 1);
        env.mock.set_local(path.clone().into(), copy(31, TIME + 2));
        env.transfers.check_edits().await;
        tokio::time::advance(QUIET).await;
        env.transfers.check_edits().await;
        stopping.entered().await;
        let paused = |env: &Env| edit_rows(env).into_iter().map(|row| (row.id, row.state)).collect::<Vec<_>>();
        assert_eq!(paused(&env), [(first.clone(), TransferState::Paused)]);
        env.transfers.check_edits().await;
        assert_eq!(paused(&env), [(first.clone(), TransferState::Paused)]);
        stopping.release();
        env.settle().await;
        assert_eq!(running.stops(), [true]);

        let started = links(&env).len();
        env.transfers.check_edits().await;
        env.settle().await;
        let rows = edit_rows(&env);
        assert_eq!(rows.len(), 1);
        assert_ne!(rows[0].id, first);
        assert_eq!(links(&env).len(), started + 1);
        assert_eq!(last(&env).request.local, PathBuf::from(&path));
    }

    #[tokio::test(start_paused = true)]
    async fn two_copies_of_one_file_ask_each_other() {
        let env = env().await;
        let first = open(&env, "b.txt").await;
        let second = open(&env, "b.txt").await;
        assert_ne!(first, second);
        save(&env, &first, copy(30, TIME + 1)).await;
        let back = last(&env);
        assert_eq!(back.request.expect, BASE);
        env.mock.remote(env.connection).put_file("/home/mock/b.txt", 30, TIME + 50, 0o644);
        env.finish(&back, Ok(())).await;

        save(&env, &second, copy(31, TIME + 2)).await;
        let other = last(&env);
        assert_eq!(
            (other.request.local.clone(), other.request.overwrite, other.request.expect),
            (PathBuf::from(&second), true, BASE)
        );
        assert!(asked(&env, &other).await.changed);
    }

    #[tokio::test(start_paused = true)]
    async fn an_edit_keeps_its_destination_after_a_route_change_or_session_close() {
        for (name, close) in [("route changed", false), ("session closed", true)] {
            let env = env().await;
            let route = env.mock.open_files(env.connection, false, None).await.unwrap().route();
            let path = open(&env, "b.txt").await;
            if close {
                env.app.sessions().close_session(env.session.clone());
                env.settle().await;
            } else {
                env.mock.remote(env.connection).set_route(1);
            }
            save(&env, &path, copy(30, TIME + 1)).await;
            let back = last(&env);
            assert_eq!(back.request.route, Some(route), "{name}");
            assert_eq!(back.request.direction, Direction::Upload, "{name}");
            assert_eq!(back.request.local, Path::new(&path), "{name}");
            assert_eq!(back.request.remote, "/home/mock/b.txt", "{name}");
        }
    }

    fn alerts(env: &Env) -> Vec<TransferAlert> {
        env.transfers.state().alerts
    }

    fn rendered(id: &'static str, name: &str, reason: Option<&str>) -> String {
        let mut text = Text::new(id).arg("name", Arg::Str(name.into()));
        if let Some(reason) = reason {
            text = text.arg("reason", Arg::Str(reason.into()));
        }
        text.render("en")
    }

    #[tokio::test(start_paused = true)]
    async fn an_edit_that_fails_or_waits_alerts() {
        let env = env().await;
        let host = env.mock.connection(env.connection).await.unwrap().unwrap().name;
        let path = open(&env, "b.txt").await;
        save(&env, &path, copy(30, TIME + 1)).await;
        env.finish(&last(&env), refused_file()).await;
        let row = edit_rows(&env)[0].clone();
        let failed = alerts(&env);
        assert_eq!(failed.len(), 1, "{failed:?}");
        let diff = || env.app.notice_diff(crate::app::NoticeSource::Transfer, false);
        let notice = &diff().post[0];
        let alert = &failed[0];
        assert_eq!(
            (&notice.id, notice.serial, &notice.title, &notice.body),
            (&alert.id, alert.serial, &alert.title, &alert.body)
        );
        assert!(notice.subtitle.is_empty());
        assert_eq!(failed[0].title, host);
        assert_eq!(failed[0].body, rendered("transfer-edit-failed", "b.txt", Some(&row.status)));
        assert!(failed[0].body.contains("b.txt") && !row.status.is_empty());
        let lang = |lang: &str| env.transfers.inner.lock().snapshot(lang, 1, 0, ConflictPolicy::Ask, None, None).alerts;
        assert_eq!(lang("en")[0].body, failed[0].body);
        assert_ne!(lang("zh-Hans")[0].body, failed[0].body);
        assert!(lang("zh-Hans")[0].body.contains("未能传回主机"));

        env.transfers.retry(row.id.clone()).unwrap();
        env.settle().await;
        assert!(alerts(&env).is_empty());
        assert_eq!(diff().withdraw, [failed[0].id.clone()]);
        env.finish(&last(&env), refused_file()).await;
        let again = alerts(&env);
        assert_eq!((again.len(), again[0].id.clone()), (1, failed[0].id.clone()));
        assert!(again[0].serial > failed[0].serial);

        save(&env, &path, copy(31, TIME + 2)).await;
        let conflict = asked(&env, &last(&env)).await;
        let waiting = alerts(&env);
        assert_eq!(waiting.len(), 1, "{waiting:?}");
        assert_eq!(waiting[0].title, host);
        assert_eq!(waiting[0].body, rendered("transfer-edit-changed", "b.txt", None));
        env.transfers.resolve(conflict.id, ConflictChoice::Skip, false).unwrap();
        env.settle().await;
        assert!(alerts(&env).is_empty());

        save(&env, &path, copy(32, TIME + 3)).await;
        let id = edit_rows(&env)[0].id.clone();
        env.transfers.pause(id.clone());
        let conflict = asked(&env, &last(&env)).await;
        assert_eq!(edit_rows(&env)[0].state, TransferState::Paused);
        let paused = alerts(&env);
        assert_eq!(paused.len(), 1);
        assert_eq!(paused[0].body, waiting[0].body);
        env.transfers.resolve(conflict.id, ConflictChoice::Skip, false).unwrap();
        env.settle().await;
        assert!(alerts(&env).is_empty());

        let odd = "c\nd\u{7}\u{1b}e.txt";
        env.mock.remote(env.connection).put_file(&format!("{HOME}/{odd}"), 20, TIME, 0o644);
        env.app.files().refresh(env.session.clone()).await.unwrap();
        let path = open(&env, odd).await;
        save(&env, &path, copy(30, TIME + 1)).await;
        env.finish(&last(&env), refused_file()).await;
        let body = alerts(&env)[0].body.clone();
        assert!(body.contains("cde.txt") && !body.chars().any(char::is_control), "{body:?}");
        env.transfers.clear_finished();
        for row in env.transfers.state().rows {
            env.transfers.remove(row.id);
        }
        env.settle().await;

        env.upload(&["/l/a.bin"], None).await.unwrap();
        env.finish(&last(&env), refused_file()).await;
        assert_eq!(env.transfers.state().rows[0].state, TransferState::Failed);
        assert!(alerts(&env).is_empty());
        env.upload(&["/l/a.bin"], None).await.unwrap();
        asked(&env, &last(&env)).await;
        assert!(alerts(&env).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn quitting_keeps_what_was_not_sent() {
        let env = env().await;
        let mut copies = Vec::new();
        for case in 0..6u64 {
            let path = open(&env, "b.txt").await;
            if case > 0 {
                save(&env, &path, copy(30 + case, TIME + case)).await;
                let running = edit_rows(&env).into_iter().find(|row| row.state == TransferState::Running);
                let id = running.unwrap().id;
                match case {
                    1 | 4 => finish(&last(&env), Ok(())),
                    2 => finish(&last(&env), refused_file()),
                    3 => finish(&last(&env), Err(FileError::Exists)),
                    _ => env.transfers.remove(id),
                }
                env.settle().await;
            }
            copies.push(PathBuf::from(path));
        }
        env.mock.set_local(copies[4].clone(), copy(40, TIME + 9));
        let mut states: Vec<String> = edit_rows(&env).into_iter().map(|row| format!("{:?}", row.state)).collect();
        states.sort();
        assert_eq!(states, ["Done", "Done", "Failed", "Waiting"]);

        let untouched = open(&env, "b.txt").await;
        let uploaded = open(&env, "b.txt").await;
        save(&env, &uploaded, copy(30, TIME + 1)).await;
        env.finish(&last(&env), Ok(())).await;
        for (path, entry) in [(untouched, copy(20, TIME)), (uploaded, copy(30, TIME + 1))] {
            env.mock.set_local(path.into(), LocalEntry { nanos: 5, ..entry });
        }
        let app = env.app.clone();
        tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
        let dir = |path: &PathBuf| path.parent().unwrap().to_owned();
        assert_eq!(
            env.mock.local_removed(),
            [copies[0].clone(), dir(&copies[0]), copies[1].clone(), dir(&copies[1])]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_edit_that_ends_after_shutdown_is_refused() {
        let env = env().await;
        env.set_parallel(2).await;
        env.upload(&["/l/a.bin"], None).await.unwrap();
        let (task, link) = opening(&env, "b.txt").await;
        env.mock.set_local(link.request.local.clone(), copy(20, TIME));
        let reads = env.calls_of(method::LOCAL_ENTRY);
        let reading = env.mock.gate(method::LOCAL_ENTRY, reads + 1);
        finish(&link, Ok(()));
        tokio::time::timeout(Duration::from_secs(10), reading.entered())
            .await
            .expect("the copy was read");
        let stopping = env.mock.gate(method::STOP_TRANSFER, env.calls_of(method::STOP_TRANSFER) + 1);

        let app = env.app.clone();
        let shut = tokio::task::spawn_blocking(move || app.shutdown());
        tokio::time::timeout(Duration::from_secs(10), stopping.entered())
            .await
            .expect("shutdown removed the rows");
        reading.release();
        assert_eq!(opened(task).await, Err(failed(&BackendError::Unavailable)));
        stopping.release();
        shut.await.unwrap();
        assert!(env.transfers.inner.lock().edits.is_empty());
        assert!(env.mock.local_removed().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn watching_checks_every_second() {
        let env = env().await;
        let path = open(&env, "b.txt").await;
        env.transfers.watch_edits();
        env.transfers.watch_edits();
        env.mock.set_local(path.clone().into(), copy(30, TIME + 1));
        let read = format!("{} {path}", method::LOCAL_ENTRY);
        let reads = || env.mock.calls().iter().filter(|call| **call == read).count();
        let before = reads();
        let mut seen = Vec::new();
        for _ in 0..3 {
            tokio::time::advance(Duration::from_secs(1)).await;
            tokio::task::yield_now().await;
            env.settle().await;
            seen.push((reads() - before, edit_rows(&env).len()));
        }
        assert_eq!(seen, [(1, 0), (2, 1), (3, 1)]);

        let app = env.app.clone();
        tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
        let (after, started) = (reads(), links(&env).len());
        env.mock.set_local(path.clone().into(), copy(31, TIME + 2));
        for _ in 0..3 {
            tokio::time::advance(Duration::from_secs(1)).await;
            tokio::task::yield_now().await;
            env.settle().await;
        }
        assert_eq!((reads(), links(&env).len()), (after, started));
        assert!(env.transfers.state().rows.is_empty());
    }
}
