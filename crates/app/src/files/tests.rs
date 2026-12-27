use super::*;
use crate::app::{AppError, app_error};
use crate::backend::mock::{MockRemote, MockScenario, method};
use crate::backend::{Backend, BackendError};
use crate::format;
use crate::i18n::{Arg, Text};
use crate::sessions::{SessionStatus, Sessions};
use crate::testing::{make, settle, start};
use rokan_core::ssh::{Disconnect, Entry, FileError, Kind, Metadata, SessionEvent, SftpError};
use rokan_term::session::Replay;
use std::sync::Arc;
use std::time::Duration;

const HOME: &str = "/home/mock";
const TIME: u64 = 1_700_000_000;

type Env = crate::testing::Env<Fixture>;

struct Fixture {
    files: Arc<Files>,
    sessions: Arc<Sessions>,
    remote: Arc<MockRemote>,
    connection: Uuid,
    session: String,
}

async fn env() -> Env {
    let (app, mock, rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    let connection = mock.connections().await.unwrap()[0].id;
    let remote = mock.remote(connection);
    remote.put_file("/home/mock/b.txt", 20, TIME, 0o644);
    remote.put_dir("/home/mock/a");
    remote.put_file("/home/mock/.hid", 1, TIME, 0o600);
    remote.put_file("/home/mock/A10", 1, TIME, 0o644);
    remote.put_file("/home/mock/A9", 1, TIME, 0o644);
    remote.put_link("/home/mock/c", "a");
    remote.put_link("/home/mock/d", "b.txt");
    remote.put_file("/home/mock/a/x", 3, TIME, 0o644);
    let sessions = app.sessions();
    let session = sessions.connect(connection.to_string());
    settle(&app).await;
    let status = sessions.state().sessions.into_iter().find(|s| s.id == session).unwrap().status;
    assert_eq!(status, SessionStatus::Connected);
    Env {
        fixture: Fixture {
            files: app.files(),
            sessions,
            remote,
            connection,
            session,
        },
        app,
        mock,
        rec,
    }
}

async fn opened() -> Env {
    let env = env().await;
    env.open().await;
    env
}

impl Env {
    fn next_listing(&self) -> crate::backend::mock::Gate {
        self.mock.gate(method::FILES_LIST, self.calls(method::FILES_LIST).len() as u32 + 1)
    }

    fn state(&self) -> FilesSnapshot {
        self.files.state(self.session.clone())
    }

    fn names(&self) -> Vec<String> {
        self.files.rows(self.session.clone(), 0, 100).rows.into_iter().map(|row| row.name).collect()
    }

    fn row(&self, name: &str) -> FileRow {
        let rows = self.files.rows(self.session.clone(), 0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap()
    }

    async fn open(&self) {
        self.files.open(self.session.clone()).await.unwrap();
    }

    async fn go(&self, path: &str) -> Result<(), AppError> {
        self.files.go(self.session.clone(), path.into()).await
    }

    async fn enter(&self, row: &str) -> Result<bool, AppError> {
        let state = self.state();
        self.files.enter(self.session.clone(), state.path, state.visit, row.into()).await
    }

    async fn up(&self) -> Result<(), AppError> {
        self.files.up(self.session.clone()).await
    }

    async fn refresh(&self) -> Result<(), AppError> {
        self.files.refresh(self.session.clone()).await
    }

    async fn make_folder(&self, name: &str) -> Result<(), AppError> {
        self.files.make_folder(self.session.clone(), HOME.into(), self.state().visit, name.into()).await
    }

    async fn rename(&self, row: &str, name: &str) -> Result<(), AppError> {
        self.files
            .rename(
                self.session.clone(),
                HOME.into(),
                self.state().visit,
                self.state().revision,
                row.into(),
                name.into(),
            )
            .await
    }

    async fn delete(&self, rows: &[&str]) -> Result<(), AppError> {
        self.files
            .delete(self.session.clone(), HOME.into(), self.state().visit, self.state().revision, Self::picked(rows))
            .await
    }

    fn picked(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|row| (*row).to_owned()).collect()
    }

    fn copy_paths(&self, rows: &[&str]) -> Result<String, AppError> {
        self.files.copy_paths(self.session.clone(), HOME.into(), self.state().visit, Self::picked(rows))
    }

    fn modes(&self, rows: &[&str]) -> Result<FileModes, AppError> {
        self.files.modes(self.session.clone(), HOME.into(), self.state().visit, Self::picked(rows))
    }

    fn place(&self, visit: u64) -> FilesPlace {
        FilesPlace {
            session: self.session.clone(),
            dir: HOME.into(),
            visit,
        }
    }

    async fn set_mode(&self, rows: &[&str], mask: u32, bits: u32) -> Result<(), AppError> {
        let FilesSnapshot { visit, revision, .. } = self.state();
        self.files.set_mode(self.place(visit), revision, Self::picked(rows), mask, bits).await
    }

    async fn move_entries(&self, rows: &[&str], to: &str) -> Result<Vec<FileMoveFailure>, AppError> {
        let FilesSnapshot { visit, revision, .. } = self.state();
        self.files
            .move_entries(self.session.clone(), HOME.into(), visit, revision, Self::picked(rows), to.into())
            .await
    }

    fn writes(&self) -> Vec<String> {
        let ops = [method::FILES_MAKE_DIR, method::FILES_RENAME, method::FILES_REMOVE, method::FILES_SET_MODE];
        self.mock
            .calls()
            .into_iter()
            .filter(|call| ops.iter().any(|op| call.split(' ').next() == Some(op)))
            .collect()
    }

    fn calls(&self, op: &str) -> Vec<String> {
        self.mock.calls().into_iter().filter(|call| call.split(' ').next() == Some(op)).collect()
    }

    async fn cwd(&self, paths: &[&str]) {
        feed(&self.sessions, &self.session, paths);
        self.settle().await;
    }

    async fn emit(&self, event: SessionEvent) {
        self.mock.emit_session(0, event);
        self.settle().await;
    }

    fn spawn(&self, work: Work) -> tokio::task::JoinHandle<Result<(), AppError>> {
        let (files, session, state) = (self.files.clone(), self.session.clone(), self.state());
        let (sessions, connection) = (self.sessions.clone(), self.connection);
        tokio::spawn(async move {
            match work {
                Work::Go(path) => files.go(session, path.into()).await,
                Work::Enter(row) => files.enter(session, state.path, state.visit, row.into()).await.map(drop),
                Work::Refresh => files.refresh(session).await,
                Work::Up => files.up(session).await,
                Work::Home => files.home(session).await,
                Work::Follow(path) => {
                    feed(&sessions, &session, &[path]);
                    Ok(())
                }
                Work::Change => {
                    files.changed(connection, HOME);
                    Ok(())
                }
            }
        })
    }
}

fn feed(sessions: &Sessions, session: &str, paths: &[&str]) {
    let reports: String = paths.iter().map(|path| format!("\x1b]7;file://h{path}\x07")).collect();
    sessions.terminal(session).unwrap().feed(reports.as_bytes());
}

#[derive(Debug, Clone, Copy)]
enum Work {
    Go(&'static str),
    Enter(&'static str),
    Refresh,
    Up,
    Home,
    Follow(&'static str),
    Change,
}

fn failure<T>(id: &'static str) -> Result<T, AppError> {
    Err(app_error(&Text::new(id)))
}

#[tokio::test]
async fn open_lists_the_home_directory_folders_first() {
    let env = env().await;
    assert_eq!(env.state().status, FilesStatus::None);
    env.open().await;
    let state = env.state();
    assert_eq!((state.status, state.path.as_str(), state.total, state.shown), (FilesStatus::Ready, HOME, 7, 6));
    assert!(state.follow && state.error.is_none());
    assert_eq!(env.names(), ["a", "A9", "A10", "b.txt", "c", "d"]);
    let file = env.row("b.txt");
    assert_eq!((file.kind, file.size, file.size_text.clone()), (FileKind::File, Some(20), format::bytes(20)));
    assert_eq!((file.id.as_str(), file.usable, file.mode_text.as_str()), ("b.txt", true, "-rw-r--r--"));
    assert_eq!(file.modified, Some(TIME as i64));
    assert!(!file.modified_text.is_empty());
    assert_eq!(file.owner, "root");
    let folder = env.row("a");
    assert_eq!(
        (folder.kind, folder.size, folder.size_text.as_str(), folder.mode_text.as_str()),
        (FileKind::Folder, None, "—", "")
    );
    assert_eq!(env.row("c").kind, FileKind::Link);
    let page = env.files.rows(env.session.clone(), 2, 2);
    let names: Vec<String> = page.rows.into_iter().map(|row| row.name).collect();
    assert_eq!((page.revision, names), (state.revision, vec!["A10".to_owned(), "b.txt".to_owned()]));
    env.remote.put_dir("/home/mock/empty");
    env.go("/home/mock/empty").await.unwrap();
    let state = env.state();
    assert_eq!((state.status, state.total, state.shown), (FilesStatus::Ready, 0, 0));
    env.go(HOME).await.unwrap();
    let (before, rows) = (env.state(), env.names());
    env.mock.fail_next(method::FILES_LIST, BackendError::File(FileError::TooMany));
    assert_eq!(env.go("/home/mock/a").await, failure("error-file-too-many"));
    assert_eq!((env.state(), env.names()), (before, rows));
}

#[tokio::test]
async fn go_resolves_typed_paths_and_keeps_the_place_on_failure() {
    let env = opened().await;
    env.go("~/a").await.unwrap();
    assert_eq!(env.state().path, "/home/mock/a");
    env.files.home(env.session.clone()).await.unwrap();
    assert_eq!(env.state().path, HOME);
    env.go("../mock/a").await.unwrap();
    assert_eq!(env.state().path, "/home/mock/a");
    env.go("~").await.unwrap();
    assert_eq!(env.state().path, HOME);
    env.go(" /home/mock/a/ ").await.unwrap();
    assert_eq!((env.state().path.as_str(), env.names()), ("/home/mock/a", vec!["x".to_owned()]));
    let before = env.state();
    assert_eq!(env.go("/nope").await, failure("error-file-not-found"));
    assert_eq!(env.state(), before);
    assert_eq!(env.state().status, FilesStatus::Ready);
    assert_eq!(env.names(), ["x"]);

    env.remote.set_home("/");
    env.remote.put_dir("/a");
    env.go("~/a").await.unwrap();
    assert_eq!(env.state().path, "/a");
    assert_eq!(
        env.calls(method::FILES_RESOLVE).last().map(String::as_str),
        Some(format!("{} /a", method::FILES_RESOLVE).as_str())
    );
}

#[tokio::test]
async fn going_to_the_current_path_keeps_its_trailing_whitespace() {
    let env = opened().await;
    env.remote.put_dir("/home/mock/a\t");
    env.refresh().await.unwrap();
    env.enter("a\t").await.unwrap();
    let path = env.state().path;
    assert_eq!(path, "/home/mock/a\t");
    env.go(&path).await.unwrap();
    assert_eq!(env.state().path, path);
    assert_eq!(
        env.calls(method::FILES_LIST).last().map(String::as_str),
        Some(format!("{} {path}", method::FILES_LIST).as_str())
    );
}

#[tokio::test]
async fn going_to_the_current_link_path_still_resolves_it() {
    let env = opened().await;
    env.enter("c").await.unwrap();
    let path = env.state().path;
    assert_eq!(path, "/home/mock/c");
    env.go(&path).await.unwrap();
    assert_eq!(env.state().path, "/home/mock/a");
}

#[tokio::test]
async fn enter_and_up() {
    let env = opened().await;
    assert_eq!(env.state().visit, 1);
    env.refresh().await.unwrap();
    env.make_folder("n").await.unwrap();
    assert_eq!(env.state().visit, 1);
    assert_eq!(env.enter("a").await, Ok(true));
    assert_eq!((env.state().path, env.state().visit), ("/home/mock/a".to_owned(), 2));
    env.up().await.unwrap();
    assert_eq!((env.state().path, env.state().visit), (HOME.to_owned(), 3));
    assert_eq!(env.go("/nope").await, failure("error-file-not-found"));
    assert_eq!(env.state().visit, 3);
    assert_eq!(env.enter("c").await, Ok(true));
    assert_eq!((env.state().path.as_str(), env.names()), ("/home/mock/c", vec!["x".to_owned()]));
    env.up().await.unwrap();
    assert_eq!(env.enter("d").await, Ok(false));
    assert_eq!(env.enter("b.txt").await, Ok(false));
    assert_eq!(env.state().path, HOME);

    let meta = Metadata {
        kind: Kind::Dir,
        size: None,
        modified: None,
        mode: None,
        ids: None,
    };
    env.remote.put_raw(
        HOME,
        Entry {
            name: "bad".into(),
            addressable: false,
            meta,
            owner: None,
        },
    );
    env.refresh().await.unwrap();
    let bad = env.row("bad");
    assert!(!bad.usable && bad.id.starts_with('/'), "{bad:?}");
    let refused = Err(app_error(&Text::new("files-not-usable").arg("name", Arg::Str("bad".into()))));
    assert_eq!(env.enter(&bad.id).await, refused);
    assert_eq!(env.enter("missing").await, failure("files-list-changed"));
    let elsewhere = env.files.enter(env.session.clone(), "/home".into(), env.state().visit, "a".into()).await;
    assert_eq!(elsewhere, failure("files-list-changed"));

    env.up().await.unwrap();
    assert_eq!(env.state().path, "/home");
    env.up().await.unwrap();
    assert_eq!(env.state().path, "/");
    let lists = env.calls(method::FILES_LIST).len();
    env.up().await.unwrap();
    env.settle().await;
    assert_eq!((env.state().path.as_str(), env.calls(method::FILES_LIST).len()), ("/", lists));
}

#[tokio::test]
async fn a_slower_earlier_listing_does_not_replace_a_later_one() {
    let env = opened().await;
    for (op, work) in [
        (method::FILES_LIST, Work::Go("/home/mock/a")),
        (method::FILES_RESOLVE, Work::Go("/home/mock/a")),
        (method::FILES_STAT, Work::Enter("c")),
    ] {
        env.go(HOME).await.unwrap();
        let gate = env.mock.gate(op, env.calls(op).len() as u32 + 1);
        let slow = env.spawn(work);
        gate.entered().await;
        env.go("/home").await.unwrap();
        assert_eq!(env.state().path, "/home");
        gate.release();
        assert_eq!(slow.await.unwrap(), Ok(()));
        env.settle().await;
        assert_eq!((env.state().path.as_str(), env.names()), ("/home", vec!["mock".to_owned()]), "{op}");
    }
}

fn opening(path: &str, row: Option<&str>) -> Option<FilesOpening> {
    Some(FilesOpening {
        path: path.into(),
        row: row.map(Into::into),
    })
}

#[tokio::test(start_paused = true)]
async fn a_navigation_that_takes_a_while_names_its_target() {
    let env = opened().await;
    let elsewhere = opening("/home", None);
    for (work, target) in [
        (Work::Enter("a"), opening("/home/mock/a", Some("a"))),
        (Work::Enter("c"), opening("/home/mock/c", Some("c"))),
        (Work::Go("/home/mock/a"), opening("/home/mock/a", None)),
        (Work::Go("/home"), elsewhere.clone()),
        (Work::Up, elsewhere),
        (Work::Home, opening("~", None)),
        (Work::Refresh, None),
        (Work::Follow("/home/mock/a"), None),
        (Work::Change, None),
    ] {
        for fails in [false, true].into_iter().filter(|fails| !fails || target.is_some()) {
            env.go(HOME).await.unwrap();
            let (gate, before) = (env.next_listing(), env.names());
            if fails {
                env.mock
                    .fail_next(method::FILES_LIST, BackendError::File(FileError::Remote(SftpError::NotFound)));
            }
            let running = env.spawn(work);
            gate.entered().await;
            assert_eq!(env.state().opening, None, "{work:?}");
            tokio::time::sleep(OPENING * 2).await;
            let state = env.state();
            assert_eq!((state.opening, state.path.as_str(), env.names()), (target.clone(), HOME, before), "{work:?}");
            gate.release();
            let _ = running.await.unwrap();
            env.settle().await;
            assert_eq!(env.state().opening, None, "{work:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_target_follows_the_last_navigation_and_goes_with_the_connection() {
    let env = opened().await;
    let first = env.next_listing();
    let slow = env.spawn(Work::Enter("a"));
    first.entered().await;
    tokio::time::sleep(OPENING * 2).await;
    let second = env.next_listing();
    let entering = env.spawn(Work::Enter("c"));
    second.entered().await;
    assert_eq!(env.state().opening, None);
    tokio::time::sleep(OPENING * 2).await;
    let target = opening("/home/mock/c", Some("c"));
    assert_eq!(env.state().opening, target);
    first.release();
    assert_eq!(slow.await.unwrap(), Ok(()));
    assert_eq!(env.state().opening, target);
    env.files.changed(env.connection, HOME);
    env.rec.until(|_| env.calls(method::FILES_LIST).len() > 3).await;
    tokio::time::sleep(OPENING).await;
    assert_eq!(env.state().opening, target);
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
    bounded(env.rec.until(|_| env.state().opening.is_none())).await;
    second.release();
    let _ = entering.await.unwrap();
}

impl Env {
    fn point(&self, row: Option<&str>) {
        self.files.point(self.here(), row.map(Into::into));
    }

    fn here(&self) -> FilesPlace {
        let state = self.state();
        FilesPlace {
            dir: state.path,
            ..self.place(state.visit)
        }
    }

    fn lists(&self) -> usize {
        self.calls(method::FILES_LIST).len()
    }

    fn listing(&self, after: u32) -> crate::backend::mock::Gate {
        self.mock.gate(method::FILES_LIST, self.lists() as u32 + after)
    }

    async fn rest_at(&self, gate: &crate::backend::mock::Gate, row: &str) {
        self.point(Some(row));
        gate.entered().await;
    }

    async fn rest(&self, row: &str) {
        self.point(Some(row));
        self.settle().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_the_pointer_rests_on_is_read_ahead() {
    for (row, inside, stats) in [("a", "x", 0), ("c", "x", 1)] {
        let env = opened().await;
        let (before, lists) = (env.state(), env.lists());
        env.point(Some(row));
        env.point(Some("b.txt"));
        env.point(None);
        env.settle().await;
        assert_eq!(env.lists(), lists);
        env.rest(row).await;
        env.rest(row).await;
        assert_eq!((env.lists(), env.state()), (lists + 1, before), "{row}");
        assert_eq!(found(&env.files, "mock"), []);
        assert_eq!(env.enter(row).await, Ok(true));
        assert_eq!((env.state().path, env.names()), (format!("{HOME}/{row}"), vec![inside.to_owned()]));
        env.settle().await;
        assert_eq!((env.lists(), env.calls(method::FILES_STAT).len()), (lists + 2, stats), "{row}");
        env.up().await.unwrap();
        env.enter(row).await.unwrap();
        assert_eq!(env.lists(), lists + 4, "{row}");
    }
    let env = opened().await;
    let lists = env.lists();
    env.rest("d").await;
    env.rest("b.txt").await;
    assert_eq!(env.lists(), lists);
}

#[tokio::test]
async fn a_folder_is_read_ahead_when_it_is_selected() {
    let env = opened().await;
    let lists = env.lists();
    env.files.select_ids(env.here(), Env::picked(&["a", "A9"]));
    env.files.select_ids(env.here(), Env::picked(&["b.txt"]));
    env.settle().await;
    assert_eq!(env.lists(), lists);
    env.files.select_ids(env.here(), Env::picked(&["a"]));
    env.settle().await;
    assert_eq!(env.lists(), lists + 1);
}

#[tokio::test(start_paused = true)]
async fn entering_a_folder_does_not_wait_for_the_read_under_way() {
    for fails in [false, true] {
        let env = opened().await;
        let (gate, lists) = (env.next_listing(), env.lists());
        if fails {
            env.mock.fail_next(method::FILES_LIST, BackendError::Unavailable);
        }
        env.rest_at(&gate, "a").await;
        env.files.select_ids(env.here(), Env::picked(&["a"]));
        env.point(Some("a"));
        tokio::time::sleep(DWELL * 2).await;
        let began = tokio::time::Instant::now();
        assert_eq!(bounded(env.spawn(Work::Enter("a"))).await.unwrap(), Ok(()));
        assert_eq!((began.elapsed(), env.lists()), (Duration::ZERO, lists + 2), "{fails}");
        let shown = env.state();
        env.remote.put_file("/home/mock/a/late", 1, TIME, 0o644);
        gate.release();
        env.settle().await;
        assert_eq!((env.state(), env.names(), env.lists()), (shown, vec!["x".to_owned()], lists + 2), "{fails}");
        assert_eq!(found(&env.files, "mock").len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_read_under_way_that_ends_first_is_shown_and_checked_by_the_other() {
    for (row, inside, changed) in [("a", "x", false), ("a", "x", true), ("c", "x", false)] {
        let env = opened().await;
        let (ahead, own) = (env.listing(1), env.listing(2));
        let lists = env.lists();
        env.rest_at(&ahead, row).await;
        let entering = env.spawn(Work::Enter(row));
        own.entered().await;
        tokio::time::sleep(OPENING * 2).await;
        let path = format!("{HOME}/{row}");
        assert_eq!(env.state().opening, opening(&path, Some(row)));
        ahead.release();
        assert_eq!(bounded(entering).await.unwrap(), Ok(()));
        let shown = env.state();
        assert_eq!((&shown.path, &shown.opening, env.names()), (&path, &None, vec![inside.to_owned()]));
        env.files.select_ids(env.here(), Env::picked(&[inside]));
        if changed {
            env.remote.put_file("/home/mock/a/y", 1, TIME, 0o644);
        }
        own.release();
        env.settle().await;
        let (now, picked) = (env.state(), env.files.focused_state(None).selection);
        assert_eq!((now.visit, picked, env.lists()), (shown.visit, vec![inside.to_owned()], lists + 2));
        assert_eq!((now.revision > shown.revision, env.names().len()), (changed, 1 + usize::from(changed)));
    }
}

#[tokio::test(start_paused = true)]
async fn a_change_during_the_check_lists_the_folder_again() {
    let env = opened().await;
    let (ahead, own) = (env.listing(1), env.listing(2));
    let lists = env.lists();
    env.rest_at(&ahead, "a").await;
    let entering = env.spawn(Work::Enter("a"));
    own.entered().await;
    ahead.release();
    assert_eq!(bounded(entering).await.unwrap(), Ok(()));
    env.files.changed(env.connection, "/home/mock/a");
    own.release();
    env.settle().await;
    assert_eq!(env.lists(), lists + 3);
}

#[tokio::test(start_paused = true)]
async fn a_read_under_way_is_dropped_once_the_user_or_the_connection_moved_on() {
    #[derive(Debug, Clone, Copy)]
    enum Event {
        Elsewhere,
        Refresh,
        Write,
        Reconnect,
    }
    for event in [Event::Elsewhere, Event::Refresh, Event::Write, Event::Reconnect] {
        let env = opened().await;
        env.remote.put_dir("/home/mock/e");
        env.refresh().await.unwrap();
        let (ahead, own) = (env.listing(1), env.listing(2));
        env.rest_at(&ahead, "a").await;
        let entering = env.spawn(Work::Enter("a"));
        own.entered().await;
        match event {
            Event::Elsewhere => env.go("/home/mock/e").await.unwrap(),
            Event::Refresh => env.refresh().await.unwrap(),
            Event::Write => env.files.changed(env.connection, "/home/mock/b.txt"),
            Event::Reconnect => {
                env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
                env.mock.emit_session(0, SessionEvent::Reconnected);
            }
        }
        tokio::time::sleep(DWELL * 2).await;
        let before = (env.state().path, env.names());
        ahead.release();
        tokio::time::sleep(DWELL * 2).await;
        assert_eq!((env.state().path, env.names()), before, "{event:?}");
        env.remote.put_file("/home/mock/a/y", 1, TIME, 0o644);
        own.release();
        bounded(entering).await.unwrap().unwrap();
        env.settle().await;
        match event {
            Event::Write => assert_eq!(env.names(), ["x", "y"]),
            _ => assert_eq!((env.state().path, env.names()), before, "{event:?}"),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_listing_read_ahead_is_checked_behind_the_folder() {
    for changed in [false, true] {
        let env = opened().await;
        env.rest("a").await;
        if changed {
            env.remote.put_file("/home/mock/a/y", 1, TIME, 0o644);
        }
        let gate = env.next_listing();
        env.enter("a").await.unwrap();
        gate.entered().await;
        let shown = env.state();
        assert_eq!(env.names(), ["x"]);
        env.files.select_ids(env.here(), Env::picked(&["x"]));
        gate.release();
        env.settle().await;
        let (now, picked) = (env.state(), env.files.focused_state(None).selection);
        assert_eq!((now.visit, picked), (shown.visit, vec!["x".to_owned()]));
        assert_eq!(now.revision > shown.revision, changed);
        assert_eq!(env.names().len(), 1 + usize::from(changed));
    }
}

#[tokio::test(start_paused = true)]
async fn one_folder_is_read_ahead_at_a_time() {
    let env = opened().await;
    env.remote.put_dir("/home/mock/e");
    env.refresh().await.unwrap();
    for (next, more) in [(Some("e"), 2), (None, 1)] {
        let (gate, lists) = (env.next_listing(), env.lists());
        env.point(Some("a"));
        gate.entered().await;
        env.point(Some("e"));
        tokio::time::sleep(DWELL * 2).await;
        env.point(next);
        tokio::time::sleep(DWELL * 2).await;
        assert_eq!(env.lists(), lists + 1);
        gate.release();
        env.settle().await;
        assert_eq!(env.lists(), lists + more, "{next:?}");
        env.files.changed(env.connection, HOME);
        env.settle().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_read_ahead_is_read_again_once_it_may_have_changed() {
    #[derive(Debug, Clone, Copy)]
    enum Event {
        Time,
        Upload,
        Write,
        Reconnect,
    }
    for event in [Event::Time, Event::Upload, Event::Write, Event::Reconnect] {
        for under_way in [false, true] {
            if under_way && matches!(event, Event::Time | Event::Reconnect) {
                continue;
            }
            let env = opened().await;
            let gate = under_way.then(|| env.next_listing());
            env.point(Some("a"));
            match &gate {
                Some(gate) => gate.entered().await,
                None => env.settle().await,
            }
            env.remote.put_file("/home/mock/a/y", 1, TIME, 0o644);
            match event {
                Event::Time => tokio::time::sleep(AHEAD).await,
                Event::Upload => env.files.changed(env.connection, "/home/mock/a/deep"),
                Event::Write => env.rename("b.txt", "b2.txt").await.unwrap(),
                Event::Reconnect => {
                    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
                    env.emit(SessionEvent::Reconnected).await;
                }
            }
            let entering = env.spawn(Work::Enter("a"));
            assert_eq!(bounded(entering).await.unwrap(), Ok(()));
            assert_eq!(env.names(), ["x", "y"], "{event:?} {under_way}");
            if let Some(gate) = gate {
                gate.release();
            }
            env.settle().await;
            assert_eq!(env.names(), ["x", "y"], "{event:?} {under_way}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_read_ahead_is_silent_and_tried_again() {
    let env = opened().await;
    let (before, lists) = (env.state(), env.lists());
    let denied = || BackendError::File(FileError::Remote(SftpError::PermissionDenied));
    env.mock.fail_next(method::FILES_LIST, denied());
    env.rest("a").await;
    assert_eq!((env.state(), env.lists()), (before, lists + 1));
    env.mock.fail_next(method::FILES_LIST, denied());
    assert!(env.enter("a").await.is_err());
    env.enter("a").await.unwrap();
    assert_eq!(env.state().path, "/home/mock/a");
}

#[tokio::test(start_paused = true)]
async fn only_the_latest_folders_read_ahead_are_kept() {
    let env = opened().await;
    for n in 0..=AHEAD_MAX {
        env.remote.put_dir(&format!("/home/mock/n{n}"));
    }
    env.refresh().await.unwrap();
    for n in 0..=AHEAD_MAX {
        env.rest(&format!("n{n}")).await;
    }
    for (row, kept) in [("n1", true), ("n0", false)] {
        env.go(HOME).await.unwrap();
        let gate = env.next_listing();
        let entering = env.spawn(Work::Enter(row));
        gate.entered().await;
        assert_eq!(env.state().path.ends_with(row), kept, "{row}");
        gate.release();
        bounded(entering).await.unwrap().unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_is_read_ahead_while_files_are_copied_or_offline() {
    let env = opened().await;
    let dir = tempfile::tempdir().unwrap();
    let (transfers, here, lists) = (env.app.transfers(), env.here(), env.lists());
    let to = dir.path().to_str().unwrap().to_owned();
    transfers
        .download(here.session, here.dir, here.visit, Env::picked(&["b.txt"]), to)
        .await
        .unwrap();
    env.rest("a").await;
    assert_eq!(env.lists(), lists);
    let link = env.mock.transfer_links()[0].clone();
    link.emit(rokan_core::ssh::TransferEvent::Finished(Ok(())));
    env.settle().await;
    env.rest("a").await;
    assert_eq!(env.lists(), lists + 1);
    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    env.rest("c").await;
    assert_eq!(env.lists(), lists + 1);
}

#[tokio::test]
async fn a_listing_for_a_closed_session_is_dropped() {
    let env = opened().await;
    let gate = env.next_listing();
    let slow = env.spawn(Work::Refresh);
    gate.entered().await;
    env.sessions.close_session(env.session.clone());
    gate.release();
    assert_eq!(slow.await.unwrap(), Ok(()));
    env.settle().await;
    assert_eq!(env.state().status, FilesStatus::None);
}

#[tokio::test]
async fn following_the_terminal() {
    let env = opened().await;
    env.cwd(&["/home/mock/a/"]).await;
    assert_eq!((env.state().status, env.state().path.as_str()), (FilesStatus::Ready, "/home/mock/a"));
    env.up().await.unwrap();
    assert_eq!(env.state().path, HOME);
    env.go("/home").await.unwrap();
    env.cwd(&["/home/mock/a"]).await;
    assert_eq!(env.state().path, "/home");
    env.cwd(&[HOME]).await;
    assert_eq!(env.state().path, HOME);

    env.files.set_follow(false).await.unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&env.mock.settings().unwrap()).unwrap();
    assert_eq!(saved["files_follow"].as_bool(), Some(false));
    assert!(!env.state().follow);
    env.cwd(&["/home/mock/a"]).await;
    assert_eq!(env.state().path, HOME);
    env.files.set_follow(true).await.unwrap();
    env.settle().await;
    assert_eq!(env.state().path, "/home/mock/a");

    env.cwd(&["/", "/home", HOME, "/home/mock/a", "/home/mock/c"]).await;
    assert_eq!((env.state().path.as_str(), env.names()), ("/home/mock/c", vec!["x".to_owned()]));

    env.mock
        .fail_next(method::FILES_LIST, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
    env.cwd(&[HOME]).await;
    let state = env.state();
    let error = Text::new("error-file-permission").render(&crate::i18n::current());
    assert_eq!((state.status, state.path.as_str(), state.error), (FilesStatus::Failed, HOME, Some(error)));
    assert_eq!((state.total, state.shown), (0, 0));
    env.open().await;
    assert_eq!(
        (env.state().status, env.state().path.as_str(), env.state().shown),
        (FilesStatus::Ready, HOME, 6)
    );
}

#[tokio::test]
async fn a_replay_hands_only_its_last_directory_to_follow() {
    let env = opened().await;
    let before = env.mock.calls().len();
    let terminal = env.sessions.terminal(&env.session).unwrap();
    terminal.replay(Replay::Begin { cols: 80, rows: 24 });
    env.cwd(&["/home", "/", "/home/mock/a"]).await;
    assert_eq!(env.state().path, HOME);
    assert_eq!(env.files.remote(&env.session).and_then(|remote| remote.cwd), None);
    terminal.replay(Replay::End);
    env.settle().await;
    assert_eq!(env.state().path, "/home/mock/a");
    let calls = env.mock.calls();
    let seen: Vec<&str> = calls[before..].iter().filter_map(|call| call.split_once(' ').map(|(_, at)| at)).collect();
    assert!(!seen.iter().any(|at| ["/", "/home"].contains(at)), "{seen:?}");
}

#[tokio::test]
async fn an_offline_session_keeps_its_rows_and_reloads_when_back() {
    let env = opened().await;
    let shown = env.state().shown;
    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!((env.state().status, env.state().shown), (FilesStatus::Offline, shown));
    assert_eq!(env.go("/home").await, failure("files-not-connected"));
    env.remote.put_file("/home/mock/new.txt", 1, TIME, 0o644);
    env.emit(SessionEvent::Reconnected).await;
    assert_eq!((env.state().status, env.state().total), (FilesStatus::Ready, 8));
    assert_eq!(
        env.calls(method::OPEN_FILES),
        [
            format!("{} interactive=false", method::OPEN_FILES),
            format!("{} interactive=false", method::OPEN_FILES)
        ]
    );

    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    env.emit(SessionEvent::Reconnecting {
        attempt: 1,
        delay: Duration::from_secs(1),
    })
    .await;
    env.cwd(&["/home/mock/a"]).await;
    assert_eq!((env.state().status, env.state().path.as_str()), (FilesStatus::Offline, HOME));
    env.emit(SessionEvent::Reconnected).await;
    assert_eq!((env.state().status, env.state().path.as_str()), (FilesStatus::Ready, "/home/mock/a"));
}

#[tokio::test]
async fn a_browser_opened_before_the_connection_counts_its_visits() {
    let env = env().await;
    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 2);
    let session = env.sessions.connect(env.connection.to_string());
    gate.entered().await;
    env.files.open(session.clone()).await.unwrap();
    let seen = || {
        let state = env.files.state(session.clone());
        (state.status, state.path, state.visit, state.actionable)
    };
    assert_eq!(seen(), (FilesStatus::Offline, String::new(), 0, false));
    let list = env.next_listing();
    gate.release();
    list.entered().await;
    let made = env
        .files
        .make_folder(session.clone(), String::new(), env.files.state(session.clone()).visit, "new".into());
    assert_eq!(made.await, failure("files-list-changed"));
    assert!(env.writes().is_empty());
    assert_eq!(seen(), (FilesStatus::Loading, String::new(), 1, false));
    list.release();
    env.settle().await;
    assert_eq!(seen(), (FilesStatus::Ready, HOME.to_owned(), 2, true));
    assert_eq!(env.files.state(session.clone()).shown, 6);

    let (files, visit) = (&env.files, env.files.state(session.clone()).visit);
    files.make_folder(session.clone(), HOME.into(), visit, "n".into()).await.unwrap();
    let revision = files.state(session.clone()).revision;
    let rename = files.rename(session.clone(), HOME.into(), visit, revision, "b.txt".into(), "z.txt".into());
    rename.await.unwrap();
    let revision = files.state(session.clone()).revision;
    files.delete(session.clone(), HOME.into(), visit, revision, vec!["z.txt".into()]).await.unwrap();
    assert_eq!(files.enter(session.clone(), HOME.into(), visit, "a".into()).await, Ok(true));
    let state = files.state(session);
    assert_eq!((state.path.as_str(), state.visit), ("/home/mock/a", 3));
    assert_eq!(
        env.writes(),
        [
            format!("{} /home/mock/n", method::FILES_MAKE_DIR),
            format!("{} /home/mock/b.txt /home/mock/z.txt", method::FILES_RENAME),
            format!("{} /home/mock/z.txt tree=false", method::FILES_REMOVE),
        ]
    );
}

#[tokio::test]
async fn a_dead_link_is_reopened_for_reads_but_writes_are_not_retried() {
    for (name, write) in [("read", false), ("write", true)] {
        let env = opened().await;
        env.remote.kill();
        if write {
            assert_eq!(env.make_folder("x").await, failure("error-file-closed"), "{name}");
            assert_eq!(env.calls(method::FILES_MAKE_DIR).len(), 1, "{name}");
            env.make_folder("x").await.unwrap();
            assert!(env.remote.names(HOME).contains(&"x".to_owned()), "{name}");
        } else {
            env.refresh().await.unwrap();
            assert_eq!(
                env.calls(method::OPEN_FILES),
                [
                    format!("{} interactive=false", method::OPEN_FILES),
                    format!("{} interactive=true", method::OPEN_FILES)
                ],
                "{name}"
            );
            assert_eq!(env.state().status, FilesStatus::Ready, "{name}");
        }
    }
}

#[tokio::test]
async fn route_changes_block_stale_reads_and_writes() {
    for (name, write) in [("reconnect", false), ("failed write", true)] {
        let env = opened().await;
        let (before, rows) = (env.state(), env.names());
        env.remote.set_route(1);
        env.remote.kill();
        assert_eq!(bounded(env.refresh()).await, failure("files-route-changed"), "{name}");
        assert_eq!((&env.state(), env.names()), (&before, rows.clone()), "{name}");
        if write {
            env.remote.set_route(0);
            env.mock
                .fail_next(method::OPEN_FILES, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
            assert_eq!(bounded(env.make_folder("new")).await, failure("error-file-permission"), "{name}");
            env.settle().await;
            assert!(env.writes().is_empty(), "{name}");
            assert_eq!((env.state(), env.names()), (before, rows), "{name}");
        } else {
            env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
            env.emit(SessionEvent::Reconnected).await;
            assert_eq!((env.state().status, env.state().revision), (FilesStatus::Ready, before.revision + 1), "{name}");
            env.refresh().await.unwrap();
        }
    }
}

#[tokio::test]
async fn rows_of_the_previous_epoch_are_not_actionable() {
    let env = env().await;
    env.remote.put_file("/home/mock/report", 1, TIME, 0o644);
    env.open().await;
    let earlier = env.state().visit;
    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert!(!env.state().actionable);
    let copy_only = [false, false, false, true, false, false, false, false, false, false, false];
    assert_eq!(menu(&env, HOME, earlier, &["a"]), items(&copy_only));
    assert_eq!(menu(&env, HOME, earlier, &[]), items(&[false; 3]));

    let gate = env.next_listing();
    env.mock.emit_session(0, SessionEvent::Reconnected);
    gate.entered().await;
    let now = env.state().visit;
    assert!(!env.state().actionable);
    let stale = [false, false, false, false, false, false, false, false, false, false, true];
    assert_eq!(menu(&env, HOME, now, &["a"]), items(&stale));
    assert_eq!(env.state().status, FilesStatus::Ready);
    assert!(env.names().contains(&"report".to_owned()));
    assert_eq!(env.delete(&["report"]).await, failure("files-list-changed"));
    assert_eq!(env.rename("report", "other").await, failure("files-list-changed"));
    assert_eq!(env.make_folder("new").await, failure("files-list-changed"));
    assert_eq!(env.enter("a").await, failure("files-list-changed"));
    assert!(env.writes().is_empty());
    let refused = Some(app_error(&Text::new("files-list-changed")));
    assert_eq!(env.files.place(&env.session, HOME, env.state().visit, None).err(), refused);
    assert_eq!(
        env.files.sources(&env.session, HOME, env.state().visit, &["report".into()]).await.err(),
        refused
    );
    assert!(env.go("/home/mock/nope").await.is_err());
    gate.release();
    env.settle().await;
    assert_eq!(env.state().path, HOME);
    assert!(env.state().actionable);
    assert_eq!(
        menu(&env, HOME, now, &["a"]),
        items(&[true, false, true, true, true, true, true, true, true, true, true])
    );
    env.delete(&["report"]).await.unwrap();
    assert_eq!(env.writes(), [format!("{} /home/mock/report tree=false", method::FILES_REMOVE)]);
}

#[tokio::test]
async fn cancelling_a_follow_keeps_the_shown_directory() {
    for (name, reconnect) in [("following", false), ("reconnecting", true)] {
        let env = opened().await;
        let relist = if reconnect {
            env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
            let gate = env.next_listing();
            env.mock.emit_session(0, SessionEvent::Reconnected);
            gate.entered().await;
            Some(gate)
        } else {
            None
        };
        let gate = env.next_listing();
        let terminal = env.sessions.terminal(&env.session).unwrap();
        terminal.feed(b"\x1b]7;file://h/home/mock/a\x07");
        gate.entered().await;
        terminal.feed(b"\x1b]7;file://h/home/mock\x07");
        let reported = async {
            while env.files.remote(&env.session).and_then(|remote| remote.cwd).as_deref() != Some(HOME) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), reported).await.expect("the report reached Files");
        if let Some(relist) = relist {
            relist.release();
        }
        gate.release();
        env.settle().await;
        assert_eq!((env.state().path.as_str(), env.state().shown), (HOME, 6), "{name}");
        if reconnect {
            env.delete(&["b.txt"]).await.expect(name);
        }
    }
}

#[tokio::test]
async fn local_unknown_and_shutdown_sessions_have_no_browser() {
    let env = env().await;
    let local = env.sessions.open_local();
    env.settle().await;
    assert_eq!(env.files.open(local.clone()).await, failure("files-no-session"));
    assert_eq!(env.files.state(local.clone()).status, FilesStatus::None);
    assert_eq!(env.files.open("nope".into()).await, failure("files-no-session"));
    assert_eq!(env.files.refresh(local).await, failure("files-no-session"));
    env.open().await;
    env.app.shutdown();
    assert_eq!(env.state().status, FilesStatus::None);
    assert!(env.files.open(env.session.clone()).await.is_err());
}

#[tokio::test]
async fn sorting_by_each_column() {
    let env = opened().await;
    let columns = env.state().columns;
    let listed: Vec<_> = columns.iter().map(|c| (c.id.as_str(), c.title.as_str(), c.sortable)).collect();
    assert_eq!(
        listed,
        [
            ("name", "Name", true),
            ("size", "Size", true),
            ("modified", "Modified", true),
            ("mode", "Permissions", false),
            ("owner", "Owner", false),
            ("actions", "", false)
        ]
    );
    let unknown = env.files.state(Uuid::nil().to_string());
    assert_eq!((unknown.columns, unknown.visit, unknown.actionable), (columns, 0, false));
    let sort = |column: &str, ascending| SortState {
        column: column.into(),
        ascending,
    };
    assert_eq!(env.state().sort, sort("name", true));
    assert_eq!(env.names(), ["a", "A9", "A10", "b.txt", "c", "d"]);
    let revision = env.state().revision;
    env.files.set_sort("name".into(), false).await.unwrap();
    assert_eq!(env.names(), ["a", "d", "c", "b.txt", "A10", "A9"]);
    assert_eq!((env.state().sort, env.state().revision), (sort("name", false), revision + 1));

    env.remote.put_file("/home/mock/s/p", 30, TIME + 2, 0o644);
    env.remote.put_file("/home/mock/s/q10", 10, TIME, 0o644);
    env.remote.put_file("/home/mock/s/q9", 10, TIME + 1, 0o644);
    env.go("/home/mock/s").await.unwrap();
    for (column, ascending, want) in [
        ("size", true, ["q9", "q10", "p"]),
        ("size", false, ["p", "q9", "q10"]),
        ("modified", true, ["q10", "q9", "p"]),
        ("modified", false, ["p", "q9", "q10"]),
    ] {
        env.files.set_sort(column.into(), ascending).await.unwrap();
        assert_eq!(env.names(), want, "{column} ascending={ascending}");
    }
    for column in ["mode", "owner"] {
        assert_eq!(env.files.set_sort(column.into(), true).await, failure("hosts-column-not-sortable"), "{column}");
    }
    assert_eq!(env.state().sort, sort("modified", false));

    let (app, _rec) = start(env.mock.clone(), "en-US").await;
    assert_eq!(app.files().state(env.session.clone()).sort, sort("modified", false));
}

#[tokio::test]
async fn awkward_names_sort_the_same_way_every_time() {
    let env = env().await;
    for name in [" x", "x\ny", "é", "E", "e", "x y", "\"q\""] {
        env.remote.put_file(&format!("/home/mock/w/{name}"), 1, TIME, 0o644);
    }
    env.open().await;
    env.go("/home/mock/w").await.unwrap();
    let sorted = [" x", "\"q\"", "E", "e", "x\ny", "x y", "é"];
    assert_eq!(env.names(), sorted);
    env.files.set_sort("name".into(), false).await.unwrap();
    assert_eq!(env.names(), ["é", "x y", "x\ny", "e", "E", "\"q\"", " x"]);
    env.files.set_sort("name".into(), true).await.unwrap();
    assert_eq!(env.names(), sorted);
}

#[tokio::test]
async fn hidden_files_and_the_filter() {
    let env = opened().await;
    let other = env.sessions.connect(env.connection.to_string());
    env.settle().await;
    env.files.open(other.clone()).await.unwrap();
    let before = env.state();
    assert!(!before.show_hidden && before.filter.is_empty());

    env.files.set_show_hidden(true).await.unwrap();
    let state = env.state();
    assert_eq!((state.shown, state.show_hidden), (7, true));
    assert!(state.revision > before.revision);
    let saved: serde_json::Value = serde_json::from_slice(&env.mock.settings().unwrap()).unwrap();
    assert_eq!(saved["files_show_hidden"].as_bool(), Some(true));
    assert_eq!(env.names(), ["a", ".hid", "A9", "A10", "b.txt", "c", "d"]);

    env.files.set_filter(env.session.clone(), " A ".into());
    let filtered = env.state();
    assert_eq!((filtered.filter.as_str(), filtered.shown, filtered.total), (" A ", 3, 7));
    assert_eq!(filtered.revision, state.revision + 1);
    assert_eq!(env.names(), ["a", "A9", "A10"]);
    let other = env.files.state(other);
    assert_eq!((other.filter.as_str(), other.shown), ("", 7));
    env.refresh().await.unwrap();
    assert_eq!(env.state().filter, " A ");
    env.go("/home/mock/a").await.unwrap();
    let state = env.state();
    assert_eq!((state.filter.as_str(), state.shown), ("", 1));
}

#[tokio::test]
async fn invalid_names_send_nothing_and_rename_never_replaces_a_late_entry() {
    let env = opened().await;
    for name in ["", "  ", "a/b", ".", "..", "x\0y"] {
        assert_eq!(env.make_folder(name).await, failure("files-invalid-name"), "{name:?}");
        assert_eq!(env.rename("b.txt", name).await, failure("files-invalid-name"), "{name:?}");
    }
    assert_eq!(env.make_folder("a").await, failure("files-name-exists"));
    assert_eq!(env.rename("b.txt", "a").await, failure("files-name-exists"));
    assert_eq!(env.rename("b.txt", "b.txt").await, Ok(()));
    env.settle().await;
    assert!(env.writes().is_empty());

    env.remote.put_file("/home/mock/late.txt", 1, TIME, 0o644);
    assert_eq!(env.rename("b.txt", "late.txt").await, failure("error-file-refused"));
    let names = env.remote.names(HOME);
    assert!(names.contains(&"b.txt".to_owned()) && names.contains(&"late.txt".to_owned()), "{names:?}");
    assert!(env.names().contains(&"late.txt".to_owned()));
    env.make_folder(" sp ").await.unwrap();
    assert_eq!(env.row(" sp ").kind, FileKind::Folder);
    env.rename("b.txt", "z.txt").await.unwrap();
    assert!(env.names().contains(&"z.txt".to_owned()) && !env.names().contains(&"b.txt".to_owned()));
}

#[tokio::test]
async fn delete_removes_files_and_folders_and_stops_at_the_first_error() {
    let env = opened().await;
    env.delete(&["c"]).await.unwrap();
    let names = env.remote.names(HOME);
    assert!(!names.contains(&"c".to_owned()) && names.contains(&"a".to_owned()), "{names:?}");
    assert_eq!(env.remote.names("/home/mock/a"), ["x"]);
    assert_eq!(env.writes(), [format!("{} /home/mock/c tree=false", method::FILES_REMOVE)]);

    env.delete(&["b.txt", "a"]).await.unwrap();
    let names = env.remote.names(HOME);
    assert!(!names.contains(&"b.txt".to_owned()) && !names.contains(&"a".to_owned()), "{names:?}");
    assert_eq!(
        env.writes()[1..],
        [
            format!("{} /home/mock/b.txt tree=false", method::FILES_REMOVE),
            format!("{} /home/mock/a tree=true", method::FILES_REMOVE)
        ]
    );
    assert_eq!(env.names(), ["A9", "A10", "d"]);

    env.remote.put_link("/home/mock/e", "A9");
    env.refresh().await.unwrap();
    env.delete(&["e"]).await.unwrap();
    let names = env.remote.names(HOME);
    assert!(!names.contains(&"e".to_owned()) && names.contains(&"A9".to_owned()), "{names:?}");
    assert_eq!(env.writes()[3..], [format!("{} /home/mock/e tree=false", method::FILES_REMOVE)]);

    let before = env.calls(method::FILES_REMOVE).len();
    assert_eq!(env.delete(&["A9", "gone", "A10"]).await, failure("files-list-changed"));
    assert_eq!(env.calls(method::FILES_REMOVE).len(), before);
    env.mock
        .fail_next(method::FILES_REMOVE, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
    let reason = Text::new("error-file-permission").render(&crate::i18n::current());
    let refused = Text::new("files-delete-failed")
        .arg("name", Arg::Str("A9".into()))
        .arg("reason", Arg::Str(reason));
    assert_eq!(env.delete(&["A9", "A10"]).await, Err(app_error(&refused)));
    assert!(env.remote.names(HOME).contains(&"A10".to_owned()));
    assert_eq!(env.calls(method::FILES_REMOVE).len(), before + 1);
}

fn named(id: &'static str, name: &str, reason: &'static str) -> Result<(), AppError> {
    let reason = Text::new(reason).render(&crate::i18n::current());
    Err(app_error(&Text::new(id).arg("name", Arg::Str(name.into())).arg("reason", Arg::Str(reason))))
}

fn unmoved(row: &str, id: &'static str, reason: &'static str) -> FileMoveFailure {
    let lang = crate::i18n::current();
    let reason = Text::new(reason).render(&lang);
    FileMoveFailure {
        row: row.into(),
        name: row.into(),
        text: Text::new(id).arg("name", Arg::Str(row.into())).arg("reason", Arg::Str(reason)).render(&lang),
        unconfirmed: id == "files-move-unconfirmed",
    }
}

#[tokio::test]
async fn copy_paths_gives_one_absolute_path_per_row_even_offline() {
    let env = opened().await;
    assert_eq!(env.copy_paths(&["b.txt"]), Ok("/home/mock/b.txt".to_owned()));
    assert_eq!(
        env.copy_paths(&["c", "a", "b.txt"]),
        Ok("/home/mock/c\n/home/mock/a\n/home/mock/b.txt".to_owned())
    );
    assert_eq!(env.copy_paths(&["b.txt", "gone"]), failure("files-list-changed"));
    let stale = env
        .files
        .copy_paths(env.session.clone(), HOME.into(), env.state().visit + 1, vec!["b.txt".into()]);
    assert_eq!(stale, failure("files-list-changed"));
    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!(env.copy_paths(&["a"]), Ok("/home/mock/a".to_owned()));
    assert_eq!(
        env.files.copy_paths(Uuid::nil().to_string(), HOME.into(), 1, vec!["a".into()]),
        failure("files-no-session")
    );
}

#[tokio::test]
async fn modes_report_mixed_bits_and_change_only_the_requested_bits() {
    let env = env().await;
    env.remote.put_file("/home/mock/key", 1, TIME, 0o600);
    env.remote.put_file("/home/mock/run.sh", 1, TIME, 0o4755);
    env.open().await;
    assert_eq!(env.modes(&["b.txt"]), Ok(FileModes { mode: 0o644, mixed: 0 }));
    assert_eq!(env.modes(&["b.txt", "key"]), Ok(FileModes { mode: 0o600, mixed: 0o044 }));
    assert_eq!(env.modes(&["run.sh"]), Ok(FileModes { mode: 0o755, mixed: 0 }));
    assert_eq!(env.modes(&["a", "b.txt"]), Ok(FileModes { mode: 0, mixed: 0o777 }));
    let link = Err(app_error(&Text::new("files-mode-kind").arg("name", Arg::Str("d".into()))));
    assert_eq!(env.modes(&["b.txt", "d"]), link);
    assert_eq!(env.modes(&["gone"]), failure("files-list-changed"));

    env.set_mode(&["b.txt", "key"], 0o100, 0o100).await.unwrap();
    assert_eq!(env.row("b.txt").mode_text, "-rwxr--r--");
    assert_eq!(env.row("key").mode_text, "-rwx------");
    env.set_mode(&["b.txt", "run.sh"], 0o022, 0o002).await.unwrap();
    assert_eq!(
        env.writes(),
        [
            format!("{} /home/mock/b.txt 744", method::FILES_SET_MODE),
            format!("{} /home/mock/key 700", method::FILES_SET_MODE),
            format!("{} /home/mock/b.txt 746", method::FILES_SET_MODE),
            format!("{} /home/mock/run.sh 4757", method::FILES_SET_MODE),
        ]
    );
    assert_eq!(env.calls(method::FILES_LSTAT).len(), 8);

    let before = env.writes().len();
    env.set_mode(&["b.txt"], 0o700, 0o700).await.unwrap();
    env.set_mode(&["b.txt"], 0, 0o777).await.unwrap();
    env.set_mode(&["b.txt"], 0o7000, 0o7000).await.unwrap();
    assert_eq!(env.writes().len(), before);
    assert_eq!(env.calls(method::FILES_LSTAT).len(), 9);

    env.remote.put_file("/home/mock/key", 1, TIME, 0o640);
    env.set_mode(&["key"], 0o001, 0o001).await.unwrap();
    assert_eq!(
        env.writes().last().map(String::as_str),
        Some(format!("{} /home/mock/key 641", method::FILES_SET_MODE).as_str())
    );
}

#[tokio::test]
async fn set_mode_refuses_links_unknown_modes_and_stops_at_the_first_error() {
    let env = env().await;
    env.remote.put_file("/home/mock/key", 1, TIME, 0o600);
    env.open().await;
    let link = Err(app_error(&Text::new("files-mode-kind").arg("name", Arg::Str("d".into()))));
    assert_eq!(env.set_mode(&["b.txt", "d"], 0o777, 0).await, link);
    assert_eq!(env.set_mode(&["b.txt", "gone"], 0o777, 0).await, failure("files-list-changed"));
    assert_eq!(env.calls(method::FILES_LSTAT), Vec::<String>::new());

    assert_eq!(env.set_mode(&["a"], 0o002, 0o002).await, named("files-mode-failed", "a", "files-mode-unknown"));
    env.mock
        .fail_next(method::FILES_SET_MODE, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
    let refused = named("files-mode-failed", "b.txt", "error-file-permission");
    assert_eq!(env.set_mode(&["b.txt", "key"], 0o001, 0o001).await, refused);
    assert_eq!(env.writes(), [format!("{} /home/mock/b.txt 645", method::FILES_SET_MODE)]);
    assert_eq!(env.row("key").mode_text, "-rw-------");

    env.remote.put_dir("/home/mock/key");
    assert_eq!(env.set_mode(&["key"], 0o001, 0o001).await, failure("files-list-changed"));
    assert_eq!(env.writes().len(), 1);
}

#[tokio::test]
async fn set_mode_reads_each_change_back_unless_the_server_sets_it_without_following() {
    let env = opened().await;
    env.set_mode(&["b.txt"], 0o100, 0o100).await.unwrap();
    assert_eq!(
        env.calls(method::FILES_LSTAT),
        [
            format!("{} /home/mock/b.txt", method::FILES_LSTAT),
            format!("{} /home/mock/b.txt", method::FILES_LSTAT)
        ]
    );

    env.remote.ignore_modes();
    let unconfirmed = named("files-mode-failed", "A9", "files-mode-unconfirmed");
    assert_eq!(env.set_mode(&["A9", "A10"], 0o100, 0o100).await, unconfirmed);
    assert_eq!(env.writes()[1..], [format!("{} /home/mock/A9 744", method::FILES_SET_MODE)]);
    assert_eq!(env.calls(method::FILES_LSTAT).len(), 4);

    env.remote.lsetstat();
    env.set_mode(&["A9"], 0o100, 0o100).await.unwrap();
    assert_eq!(env.calls(method::FILES_LSTAT).len(), 5);
}

#[tokio::test]
async fn move_entries_renames_into_the_folder_and_lists_what_failed() {
    let env = env().await;
    env.remote.put_file("/home/mock/a/A10", 1, TIME, 0o644);
    env.open().await;
    let source = env.sessions.connect(env.connection.to_string());
    let destination = env.sessions.connect(env.connection.to_string());
    env.settle().await;
    env.files.open(source.clone()).await.unwrap();
    env.files.open(destination.clone()).await.unwrap();
    env.files.go(destination.clone(), "/home/mock/a".into()).await.unwrap();
    let contains = |session: &String| env.files.rows(session.clone(), 0, 100).rows.iter().any(|row| row.name == "b.txt");
    assert!(contains(&source) && !contains(&destination));
    assert_eq!(env.move_entries(&["b.txt", "c"], "a").await, Ok(vec![]));
    assert!(!contains(&source) && contains(&destination));
    assert_eq!(env.remote.names("/home/mock/a"), ["A10", "b.txt", "c", "x"]);
    assert_eq!(env.names(), ["a", "A9", "A10", "d"]);
    assert_eq!(
        env.writes(),
        [
            format!("{} /home/mock/b.txt /home/mock/a/b.txt", method::FILES_RENAME),
            format!("{} /home/mock/c /home/mock/a/c", method::FILES_RENAME)
        ]
    );

    assert_eq!(
        env.move_entries(&["A10", "A9"], "~/a").await,
        Ok(vec![unmoved("A10", "files-move-failed", "error-file-refused")])
    );
    assert_eq!(env.remote.names("/home/mock/a"), ["A10", "A9", "b.txt", "c", "x"]);
    assert_eq!(env.names(), ["a", "A10", "d"]);

    env.remote.put_file("/home/mock/a/d", 1, TIME, 0o644);
    env.remote.put_file("/home/mock/e", 1, TIME, 0o644);
    env.refresh().await.unwrap();
    assert_eq!(
        env.move_entries(&["A10", "d", "e"], "/home/mock/a").await,
        Ok(vec![
            unmoved("A10", "files-move-failed", "error-file-refused"),
            unmoved("d", "files-move-failed", "error-file-refused"),
        ])
    );
    assert_eq!(env.names(), ["a", "A10", "d"]);
}

#[tokio::test]
async fn move_entries_refuses_a_missing_target_a_file_and_a_folder_into_itself() {
    let env = env().await;
    env.remote.put_dir("/home/mock/a/sub");
    env.open().await;
    let renames = env.calls(method::FILES_RENAME).len();
    assert_eq!(env.move_entries(&["b.txt"], "/nope").await, failure("error-file-not-found"));
    assert_eq!(env.move_entries(&["b.txt"], "A9").await, failure("files-move-not-folder"));
    let into = Err(app_error(&Text::new("files-move-into-itself").arg("name", Arg::Str("a".into()))));
    assert_eq!(env.move_entries(&["b.txt", "a"], "a").await, into);
    assert_eq!(env.move_entries(&["a", "b.txt"], "a/sub").await, into);
    assert_eq!(env.move_entries(&["b.txt"], "gone/..").await, Ok(vec![]));
    assert_eq!(env.move_entries(&["b.txt"], HOME).await, Ok(vec![]));
    assert_eq!(env.move_entries(&["b.txt", "gone"], "a").await, failure("files-list-changed"));
    assert_eq!(env.calls(method::FILES_RENAME).len(), renames);
    assert!(env.names().contains(&"b.txt".to_owned()));

    env.move_entries(&["b.txt"], "a/sub/").await.unwrap();
    assert_eq!(env.remote.names("/home/mock/a/sub"), ["b.txt"]);
}

#[tokio::test]
async fn move_entries_reports_each_row_and_whether_its_result_is_known() {
    let env = env().await;
    env.remote.put_file("/home/mock/a/A10", 1, TIME, 0o644);
    env.open().await;
    env.mock
        .fail_next(method::FILES_RENAME, BackendError::File(FileError::Remote(SftpError::Timeout)));
    let renames = env.calls(method::FILES_RENAME).len();
    let failures = env.move_entries(&["b.txt", "A10", "A9"], "a").await.unwrap();
    assert_eq!(
        failures,
        [
            unmoved("b.txt", "files-move-unconfirmed", "error-file-timeout"),
            unmoved("A10", "files-move-failed", "error-file-timeout"),
            unmoved("A9", "files-move-failed", "error-file-timeout"),
        ]
    );
    let report = move_report(failures);
    assert_eq!(report.retry, ["A10", "A9"]);
    assert_eq!(report.error.matches("b.txt").count(), 1);
    assert_eq!(env.calls(method::FILES_RENAME).len(), renames + 1);
    assert_eq!(
        env.move_entries(&["A10", "A9"], "a").await,
        Ok(vec![unmoved("A10", "files-move-failed", "error-file-refused")])
    );
    assert_eq!(env.remote.names("/home/mock/a"), ["A10", "A9", "x"]);
}

#[tokio::test]
async fn move_entries_keeps_the_typed_destination_and_checks_the_resolved_folders() {
    let env = env().await;
    env.remote.put_dir("/home/mock/a ");
    env.remote.put_dir("/home/mock/a/sub/inner");
    env.open().await;
    env.move_entries(&["b.txt"], "a ").await.unwrap();
    assert_eq!(env.remote.names("/home/mock/a "), ["b.txt"]);
    assert_eq!(env.remote.names("/home/mock/a"), ["sub", "x"]);

    assert_eq!(env.enter("c").await, Ok(true));
    let state = env.state();
    assert_eq!(state.path, "/home/mock/c");
    let moving = |rows: &[&str], to: &str| {
        let rows = rows.iter().map(|row| (*row).to_owned()).collect();
        env.files
            .move_entries(env.session.clone(), state.path.clone(), state.visit, state.revision, rows, to.into())
    };
    let renames = env.calls(method::FILES_RENAME).len();
    assert_eq!(moving(&["x"], "/home/mock/a").await, Ok(vec![]));
    let into = Err(app_error(&Text::new("files-move-into-itself").arg("name", Arg::Str("sub".into()))));
    assert_eq!(moving(&["x", "sub"], "sub/inner").await, into);
    assert_eq!(env.calls(method::FILES_RENAME).len(), renames);
    moving(&["x"], "sub").await.unwrap();
    assert_eq!(
        env.calls(method::FILES_RENAME)[renames..],
        [format!("{} /home/mock/a/x /home/mock/a/sub/x", method::FILES_RENAME)]
    );
}

#[tokio::test]
async fn a_selection_from_another_directory_is_refused() {
    let env = env().await;
    env.remote.put_file("/home/mock/a/b.txt", 1, TIME, 0o644);
    env.open().await;
    env.cwd(&["/home/mock/a"]).await;
    assert_eq!(env.state().path, "/home/mock/a");
    assert_eq!(env.delete(&["b.txt"]).await, failure("files-list-changed"));
    assert_eq!(env.rename("b.txt", "n").await, failure("files-list-changed"));
    assert_eq!(env.make_folder("n").await, failure("files-list-changed"));
    env.settle().await;
    assert!(env.writes().is_empty());
    assert!(env.remote.names(HOME).contains(&"b.txt".to_owned()));
    assert!(env.remote.names("/home/mock/a").contains(&"b.txt".to_owned()));
}

#[tokio::test]
async fn a_lossy_name_never_matches_a_real_one() {
    let env = env().await;
    let name = "caf\u{FFFD}";
    env.remote.put_file(&format!("{HOME}/{name}"), 1, TIME, 0o644);
    let meta = Metadata {
        kind: Kind::File,
        size: None,
        modified: None,
        mode: None,
        ids: None,
    };
    env.remote.put_raw(
        HOME,
        Entry {
            name: name.into(),
            addressable: false,
            meta,
            owner: None,
        },
    );
    env.open().await;
    let rows: Vec<FileRow> = env
        .files
        .rows(env.session.clone(), 0, 100)
        .rows
        .into_iter()
        .filter(|row| row.name == name)
        .collect();
    let (real, lossy) = (rows.iter().find(|row| row.usable).unwrap(), rows.iter().find(|row| !row.usable).unwrap());
    assert_ne!(real.id, lossy.id);
    let refused = Err(app_error(&Text::new("files-not-usable").arg("name", Arg::Str(name.into()))));
    assert_eq!(env.delete(&[lossy.id.as_str()]).await, refused);
    assert_eq!(env.delete(&[real.id.as_str(), "missing"]).await, failure("files-list-changed"));
    env.settle().await;
    assert!(env.writes().is_empty());
    env.delete(&[real.id.as_str()]).await.unwrap();
    assert_eq!(env.writes(), [format!("{} /home/mock/{name} tree=false", method::FILES_REMOVE)]);
    let left: Vec<bool> = env
        .files
        .rows(env.session.clone(), 0, 100)
        .rows
        .into_iter()
        .filter(|row| row.name == name)
        .map(|row| row.usable)
        .collect();
    assert_eq!(left, [false]);
}

async fn bounded<T>(work: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(5);
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| panic!("the action did not return within {limit:?}"))
}

#[tokio::test]
async fn a_write_does_not_cancel_a_navigation_in_flight() {
    let env = env().await;
    bounded(env.open()).await;
    let gate = env.next_listing();
    let entering = env.spawn(Work::Enter("a"));
    gate.entered().await;
    bounded(env.delete(&["b.txt"])).await.unwrap();
    gate.release();
    assert_eq!(bounded(entering).await.unwrap(), Ok(()));
    env.settle().await;
    assert_eq!(env.state().path, "/home/mock/a");
    assert_eq!(
        env.calls(method::FILES_REMOVE),
        [format!("{} /home/mock/b.txt tree=false", method::FILES_REMOVE)]
    );
}

#[tokio::test(start_paused = true)]
async fn a_write_during_a_sweep_waits_for_a_listing_that_covers_it() {
    let env = env().await;
    bounded(env.open()).await;
    let lists = env.calls(method::FILES_LIST).len();
    let first = env.mock.gate(method::FILES_LIST, lists as u32 + 1);
    let second = env.mock.gate(method::FILES_LIST, lists as u32 + 2);
    env.files.changed(env.connection, HOME);
    first.entered().await;
    let (files, session, visit) = (env.files.clone(), env.session.clone(), env.state().visit);
    let mut made = tokio::spawn(async move { files.make_folder(session, HOME.into(), visit, "new".into()).await });
    assert!(tokio::time::timeout(Duration::from_secs(1), &mut made).await.is_err());
    assert_eq!(env.calls(method::FILES_MAKE_DIR), [format!("{} /home/mock/new", method::FILES_MAKE_DIR)]);
    first.release();
    second.entered().await;
    assert!(tokio::time::timeout(Duration::from_secs(1), &mut made).await.is_err());
    second.release();
    assert_eq!(bounded(made).await.unwrap(), Ok(()));
    assert_eq!(env.row("new").kind, FileKind::Folder);
}

#[tokio::test]
async fn an_older_listing_does_not_replace_a_newer_one() {
    let env = env().await;
    bounded(env.open()).await;
    let gate = env.next_listing();
    let refreshing = env.spawn(Work::Refresh);
    gate.entered().await;
    let before = env.state().revision;
    env.remote.put_file("/home/mock/new", 1, TIME, 0o644);
    env.files.changed(env.connection, HOME);
    bounded(env.rec.until(|_| env.state().revision > before)).await;
    let rows = env.names();
    env.remote.put_file("/home/mock/ghost", 1, TIME, 0o644);
    gate.release();
    assert_eq!(bounded(refreshing).await.unwrap(), Ok(()));
    env.settle().await;
    assert_eq!(env.names(), rows);
}

#[tokio::test]
async fn a_change_behind_a_failed_navigation_is_still_listed() {
    let env = env().await;
    bounded(env.open()).await;
    let gate = env.next_listing();
    env.files.changed(env.connection, HOME);
    gate.entered().await;
    env.remote.put_file("/home/mock/up", 1, TIME, 0o644);
    env.files.changed(env.connection, HOME);
    env.mock
        .fail_next(method::FILES_RESOLVE, BackendError::File(FileError::Remote(SftpError::NotFound)));
    assert_eq!(bounded(env.go("/missing")).await, failure("error-file-not-found"));
    gate.release();
    env.settle().await;
    assert_eq!(env.state().path, HOME);
    assert!(env.names().contains(&"up".to_owned()), "{:?}", env.names());
}

#[tokio::test]
async fn stale_sweeps_do_not_hold_writes_after_navigation_or_refresh() {
    for (dir, name) in [("/home/mock/logs", "x2"), (HOME, "x3")] {
        let env = opened().await;
        let gate = env.next_listing();
        let first = if dir == HOME {
            env.files.changed(env.connection, HOME);
            None
        } else {
            env.remote.put_dir(dir);
            let (files, session, visit) = (env.files.clone(), env.session.clone(), env.state().visit);
            Some(tokio::spawn(async move { files.make_folder(session, HOME.into(), visit, "x1".into()).await }))
        };
        gate.entered().await;
        if dir == HOME {
            bounded(env.refresh()).await.unwrap();
        } else {
            bounded(env.go(dir)).await.unwrap();
        }
        let made = env.files.make_folder(env.session.clone(), dir.into(), env.state().visit, name.into());
        assert_eq!(bounded(made).await, Ok(()), "{dir}");
        let rows = env.names();
        assert!(rows.contains(&name.to_owned()), "{dir}: {rows:?}");
        gate.release();
        if let Some(first) = first {
            assert_eq!(bounded(first).await.unwrap(), Ok(()), "{dir}");
        }
        env.settle().await;
        assert_eq!(env.names(), rows, "{dir}");
        assert_eq!((env.state().path.as_str(), env.state().status), (dir, FilesStatus::Ready), "{dir}");
    }
}

async fn refused_at(env: &Env, visit: u64, file: &str) {
    let (lists, writes) = (env.calls(method::FILES_LIST).len(), env.writes().len());
    let (files, session) = (&env.files, &env.session);
    let delete = files.delete(session.clone(), HOME.into(), visit, env.state().revision, vec![file.into()]).await;
    assert_eq!(delete, failure("files-list-changed"));
    let rename = files.rename(session.clone(), HOME.into(), visit, env.state().revision, file.into(), "g2".into());
    assert_eq!(rename.await, failure("files-list-changed"));
    let made = files.make_folder(session.clone(), HOME.into(), visit, "n".into()).await;
    assert_eq!(made, failure("files-list-changed"));
    let entered = files.enter(session.clone(), HOME.into(), visit, "a".into()).await;
    assert_eq!(entered, failure("files-list-changed"));
    env.settle().await;
    assert_eq!((env.calls(method::FILES_LIST).len(), env.writes().len()), (lists, writes));
}

async fn works_at(env: &Env, visit: u64, made: &str, (from, to): (&str, &str), deleted: &str) {
    let (files, session) = (&env.files, &env.session);
    files.make_folder(session.clone(), HOME.into(), visit, made.into()).await.unwrap();
    let rename = files.rename(session.clone(), HOME.into(), visit, env.state().revision, from.into(), to.into());
    rename.await.unwrap();
    files
        .delete(session.clone(), HOME.into(), visit, env.state().revision, vec![deleted.into()])
        .await
        .unwrap();
    assert_eq!(files.enter(session.clone(), HOME.into(), visit, "a".into()).await, Ok(true));
    assert_eq!(env.state().path, "/home/mock/a");
}

#[tokio::test]
async fn a_row_action_of_an_earlier_visit_is_refused() {
    let env = env().await;
    env.remote.put_file("/home/mock/f", 1, TIME, 0o644);
    env.remote.put_file("/home/mock/h", 1, TIME, 0o644);
    env.open().await;
    let earlier = env.state().visit;
    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    env.emit(SessionEvent::Reconnected).await;
    let state = env.state();
    assert_eq!((state.path.as_str(), state.visit, state.actionable), (HOME, earlier + 1, true));
    refused_at(&env, earlier, "f").await;
    assert!(env.writes().is_empty());
    let now = env.state().visit;
    works_at(&env, now, "n", ("f", "g"), "h").await;

    env.up().await.unwrap();
    assert_eq!(env.state().path, HOME);
    refused_at(&env, now, "g").await;
    works_at(&env, env.state().visit, "n2", ("g", "k"), "n").await;
    assert_eq!(
        env.writes(),
        [
            format!("{} /home/mock/n", method::FILES_MAKE_DIR),
            format!("{} /home/mock/f /home/mock/g", method::FILES_RENAME),
            format!("{} /home/mock/h tree=false", method::FILES_REMOVE),
            format!("{} /home/mock/n2", method::FILES_MAKE_DIR),
            format!("{} /home/mock/g /home/mock/k", method::FILES_RENAME),
            format!("{} /home/mock/n tree=true", method::FILES_REMOVE),
        ]
    );
}

#[tokio::test]
async fn replacement_or_cleared_rows_invalidate_the_previous_visit() {
    for (name, clear) in [("replaced", false), ("cleared after failed relist", true)] {
        let env = env().await;
        env.remote.put_file("/home/mock/report", 1, TIME, 0o644);
        env.open().await;
        let old = env.state().visit;
        if clear {
            let denied = || BackendError::File(FileError::Remote(SftpError::PermissionDenied));
            env.mock.fail_next(method::FILES_LIST, denied());
            assert_eq!(env.refresh().await, failure("error-file-permission"), "{name}");
            let state = env.state();
            assert_eq!((state.status, state.total, state.visit), (FilesStatus::Ready, 8, old), "{name}");

            env.mock.fail_next(method::FILES_LIST, denied());
            env.files.changed(env.connection, HOME);
            env.settle().await;
            let state = env.state();
            assert_eq!(
                (state.status, state.path.as_str(), state.total, state.visit),
                (FilesStatus::Failed, HOME, 0, old + 1),
                "{name}"
            );
        }
        env.remote.put_dir("/home/mock/report");
        env.remote.put_file("/home/mock/report/inner", 1, TIME, 0o644);
        env.refresh().await.unwrap();
        let new = env.state().visit;
        assert_eq!((env.state().status, new), (FilesStatus::Ready, old + 1), "{name}");
        let (files, session) = (&env.files, &env.session);
        let delete = files
            .delete(session.clone(), HOME.into(), old, env.state().revision, vec!["report".into()])
            .await;
        assert_eq!(delete, failure("files-list-changed"), "{name}");
        if !clear {
            let rename = files.rename(session.clone(), HOME.into(), old, env.state().revision, "report".into(), "r".into());
            assert_eq!(rename.await, failure("files-list-changed"), "{name}");
        }
        env.settle().await;
        assert!(env.writes().is_empty(), "{name}");
        files
            .delete(session.clone(), HOME.into(), new, env.state().revision, vec!["report".into()])
            .await
            .unwrap();
        assert_eq!(env.writes(), [format!("{} /home/mock/report tree=true", method::FILES_REMOVE)], "{name}");
        if !clear {
            assert_eq!(env.state().visit, new, "{name}");

            env.remote.put_file("/home/mock/report", 1, TIME, 0o644);
            env.refresh().await.unwrap();
            env.remote.put_file("/home/mock/report", 9, TIME + 1, 0o600);
            env.refresh().await.unwrap();
            env.delete(&["report"]).await.unwrap();
            assert_eq!((env.state().visit, env.state().actionable), (new, true), "{name}");
        }
    }
}

fn menu(env: &Env, dir: &str, visit: u64, rows: &[&str]) -> Vec<(FileAction, bool)> {
    let items = env.files.menu(env.session.clone(), dir.into(), visit, Env::picked(rows));
    items.into_iter().map(|item| (item.action, item.enabled)).collect()
}

fn items(enabled: &[bool]) -> Vec<(FileAction, bool)> {
    use FileAction::{CopyPath, Delete, Download, Move, NewFolder, Open, OpenExternal, Permissions, Refresh, Rename, Upload};
    let actions: &[FileAction] = if enabled.len() == 3 {
        &[NewFolder, Upload, Refresh]
    } else {
        &[
            Open,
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
        ]
    };
    actions.iter().copied().zip(enabled.iter().copied()).collect()
}

#[tokio::test]
async fn the_menu_follows_the_selection() {
    let env = env().await;
    let dir = "/home/mock/m";
    env.remote.put_dir("/home/mock/m/d");
    env.remote.put_file("/home/mock/m/f", 1, TIME, 0o644);
    env.remote.put_link("/home/mock/m/l", "d");
    env.remote.put_other("/home/mock/m/s");
    let meta = Metadata {
        kind: Kind::File,
        size: None,
        modified: None,
        mode: None,
        ids: None,
    };
    env.remote.put_raw(
        dir,
        Entry {
            name: "bad".into(),
            addressable: false,
            meta,
            owner: None,
        },
    );
    env.open().await;
    env.go(dir).await.unwrap();
    let (v, bad) = (env.state().visit, env.row("bad").id);
    let refused = [false, false, false, false, false, false, false, false, true, true, true];
    let stale = [false, false, false, false, false, false, false, false, false, false, true];
    assert_eq!(menu(&env, dir, v, &[]), items(&[true, true, true]));
    assert_eq!(
        menu(&env, dir, v, &["d"]),
        items(&[true, false, true, true, true, true, true, true, true, true, true])
    );
    assert_eq!(menu(&env, dir, v, &["f"]), items(&[true; 11]));
    assert_eq!(
        menu(&env, dir, v, &["l"]),
        items(&[true, true, true, true, true, true, false, true, true, true, true])
    );
    assert_eq!(
        menu(&env, dir, v, &["s"]),
        items(&[false, false, false, true, true, true, false, true, true, true, true])
    );
    assert_eq!(
        menu(&env, dir, v, &["d", "f"]),
        items(&[false, false, true, true, false, true, true, true, true, true, true])
    );
    assert_eq!(
        menu(&env, dir, v, &["f", "l"]),
        items(&[false, false, true, true, false, true, false, true, true, true, true])
    );
    assert_eq!(menu(&env, dir, v, &[bad.as_str()]), items(&refused));
    assert_eq!(menu(&env, dir, v, &["missing"]), items(&refused));
    assert_eq!(menu(&env, HOME, v, &["d"]), items(&stale));
    assert_eq!(menu(&env, dir, v - 1, &["d"]), items(&stale));
    assert_eq!(menu(&env, dir, v - 1, &[]), items(&[false, false, true]));
    let unknown = env.files.menu(Uuid::nil().to_string(), dir.into(), v, vec!["d".into()]);
    assert_eq!(unknown, []);

    env.app.settings().set_file_opener(crate::settings::FileOpener::External).await.unwrap();
    assert_eq!(menu(&env, dir, v, &["f"])[1], (FileAction::OpenBuiltIn, true));
}

#[tokio::test]
async fn locate_follows_the_visible_order() {
    let env = env().await;
    for name in ["b", "a", ".h"] {
        env.remote.put_file(&format!("/home/mock/l/{name}"), 1, TIME, 0o644);
    }
    env.open().await;
    env.go("/home/mock/l").await.unwrap();
    let locate = || env.files.locate(env.session.clone(), ["a", "b", ".h", "x"].map(String::from).to_vec());
    let before = env.state().revision;
    let places = locate();
    assert_eq!((places.revision, places.indexes), (before, vec![Some(0), Some(1), None, None]));
    env.files.set_sort("name".into(), false).await.unwrap();
    let places = locate();
    assert_eq!(places.indexes, [Some(1), Some(0), None, None]);
    assert!(places.revision > before);
    assert_eq!(places.revision, env.state().revision);
    let unknown = env.files.locate(Uuid::nil().to_string(), vec!["a".into()]);
    assert_eq!(
        unknown,
        FilePlaces {
            revision: 0,
            indexes: vec![None]
        }
    );
}

fn found(files: &Files, query: &str) -> Vec<(String, String)> {
    let found = files.search(query.into());
    assert!(
        found
            .iter()
            .all(|result| matches!(result.kind, crate::hosts::SearchKind::File | crate::hosts::SearchKind::Folder))
    );
    found.into_iter().map(|result| (result.name, result.detail)).collect()
}

fn hit(name: &str, path: &str) -> (String, String) {
    (name.to_owned(), format!("db-1 · {path}"))
}

async fn hosts_listed(env: &Env) {
    env.app.hosts().reload().await.unwrap();
    assert_eq!(env.app.hosts().known(env.connection).as_deref(), Some("db-1"));
}

#[tokio::test]
async fn recent_paths_track_manual_navigation_and_limit_results_to_known_hosts() {
    let env = env().await;
    hosts_listed(&env).await;
    env.open().await;
    env.cwd(&["/home"]).await;
    assert_eq!(env.state().path, "/home");
    env.settle().await;
    assert!(found(&env.files, "/").is_empty());
    env.go(HOME).await.unwrap();
    assert!(env.enter("a").await.unwrap());
    env.up().await.unwrap();
    env.refresh().await.unwrap();
    env.settle().await;
    assert_eq!(found(&env.files, "/"), [hit("mock", HOME), hit("a", "/home/mock/a")]);
    assert_eq!(found(&env.files, "MOCK  /a"), [hit("a", "/home/mock/a")]);
    assert_eq!(env.files.search("/a".into())[0].kind, crate::hosts::SearchKind::Folder);
    assert!(found(&env.files, "  ").is_empty());
    assert!(found(&env.files, "\u{301}").is_empty());
    let connection = env.connection;
    let used: Vec<(bool, String)> = (0..12).map(|n| (false, format!("/srv/f{n}"))).collect();
    env.files.used(connection, used);
    env.files.used(Uuid::from_u128(99), vec![(true, "/srv/gone".into())]);
    env.settle().await;
    let names: Vec<String> = found(&env.files, "srv").into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["f11", "f10", "f9", "f8", "f7", "f6", "f5", "f4", "f3", "f2"]);
    assert_eq!(env.files.search("f11".into())[0].kind, crate::hosts::SearchKind::File);
    env.files.used(connection, vec![(true, "/".into())]);
    env.settle().await;
    assert_eq!(found(&env.files, "/")[0], hit("/", "/"));
}

#[tokio::test]
async fn recent_paths_stay_after_a_restart_and_go_with_their_connection() {
    let env = env().await;
    hosts_listed(&env).await;
    env.files.used(env.connection, vec![(true, "/srv".into())]);
    env.settle().await;
    let id = env.files.search("srv".into())[0].id.clone();

    let (again, _) = start(env.mock.clone(), "en-US").await;
    again.hosts().reload().await.unwrap();
    assert!(again.files().search("srv".into()).is_empty());
    again.files().reload_recent().await.unwrap();
    assert_eq!(found(&again.files(), "srv"), [hit("srv", "/srv")]);

    env.sessions.close_session(env.session.clone());
    env.settle().await;
    again.hosts().delete(vec![env.connection.to_string()], Vec::new()).await.unwrap();
    assert!(found(&again.files(), "srv").is_empty());
    assert_eq!(again.files().recent_connection(id.clone()), failure("error-file-not-found"));
    assert!(env.mock.recent_paths().await.unwrap().is_empty());

    env.app.hosts().reload().await.unwrap();
    assert_eq!(env.files.recent_connection(id.clone()), failure("error-connection-not-found"));
    assert_eq!(env.files.recent_connection(id), failure("error-file-not-found"));
    env.files.used(env.connection, vec![(true, "/late".into())]);
    env.settle().await;
    assert!(env.mock.recent_paths().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_lock_empties_the_recent_paths_until_they_are_read_again() {
    let env = env().await;
    hosts_listed(&env).await;
    env.app.set_password(None, "pw".into()).await.unwrap();
    env.files.used(env.connection, vec![(true, "/srv".into())]);
    env.settle().await;
    env.app.lock().await;
    assert!(found(&env.files, "srv").is_empty());
    env.app.unlock("pw".into()).await;
    env.files.reload_recent().await.unwrap();
    assert_eq!(found(&env.files, "srv"), [hit("srv", "/srv")]);
}

fn recent_id(env: &Env, path: &str) -> String {
    let found = env
        .files
        .search(path.into())
        .into_iter()
        .find(|result| result.detail.ends_with(&format!(" · {path}")));
    found.unwrap().id
}

async fn used(env: &Env, paths: &[(bool, &str)]) {
    hosts_listed(env).await;
    let used = paths.iter().map(|&(folder, path)| (folder, path.to_owned())).collect();
    env.files.used(env.connection, used);
    env.settle().await;
}

fn landed(env: &Env, name: Option<&str>, note: Option<&'static str>) -> Result<Option<FileReveal>, AppError> {
    let state = env.state();
    Ok(Some(FileReveal {
        session: env.session.clone(),
        dir: state.path,
        visit: state.visit,
        name: name.map(str::to_owned),
        note: note.map(|id| Text::new(id).render("en")),
    }))
}

#[tokio::test]
async fn reveal_lists_a_folder_or_a_files_folder_and_drops_a_missing_path() {
    let env = opened().await;
    env.go("/").await.unwrap();
    used(&env, &[(true, "/home/mock/a"), (false, "/home/mock/b.txt"), (true, "/gone")]).await;
    let (folder, file, gone) = (recent_id(&env, "/home/mock/a"), recent_id(&env, "/home/mock/b.txt"), recent_id(&env, "/gone"));
    assert_eq!(env.files.recent_connection(file.clone()), Ok(env.connection.to_string()));
    assert_eq!(env.files.recent_connection("nope".into()), failure("error-file-not-found"));

    let revealed = env.files.reveal(env.session.clone(), folder).await;
    assert_eq!((env.state().status, env.state().path.as_str()), (FilesStatus::Ready, "/home/mock/a"));
    assert_eq!(revealed, landed(&env, None, None));
    let revealed = env.files.reveal(env.session.clone(), file.clone()).await;
    assert_eq!(env.state().path, HOME);
    assert_eq!(revealed, landed(&env, Some("b.txt"), None));

    assert_eq!(env.files.reveal(env.session.clone(), gone.clone()).await, failure("error-file-not-found"));
    assert_eq!(env.state().path, HOME);
    env.settle().await;
    assert!(found(&env.files, "gone").is_empty());
    assert_eq!(env.files.reveal(env.session.clone(), gone).await, failure("error-file-not-found"));

    env.emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!(env.files.reveal(env.session.clone(), file.clone()).await, failure("files-not-connected"));
    assert_eq!(env.files.reveal(Uuid::nil().to_string(), file).await, failure("files-no-session"));
}

#[tokio::test]
async fn a_reveal_wins_over_the_first_listing_and_the_first_directory_report() {
    let env = env().await;
    used(&env, &[(false, "/home/mock/b.txt")]).await;
    let file = recent_id(&env, "/home/mock/b.txt");
    let gate = env.next_listing();
    let opening = tokio::spawn({
        let (files, session) = (env.files.clone(), env.session.clone());
        async move { files.open(session).await }
    });
    gate.entered().await;
    assert_eq!(env.state().status, FilesStatus::Loading);
    let revealed = bounded(env.files.reveal(env.session.clone(), file.clone())).await;
    assert_eq!(revealed, landed(&env, Some("b.txt"), None));
    env.sessions.terminal(&env.session).unwrap().feed(b"\x1b]7;file://h/home\x07");
    gate.release();
    bounded(opening).await.unwrap().unwrap();
    env.settle().await;
    assert_eq!(env.state().path, HOME);

    env.cwd(&["/home/mock/a"]).await;
    assert_eq!(env.state().path, "/home/mock/a");
    let gate = env.next_listing();
    let revealing = tokio::spawn({
        let (files, session) = (env.files.clone(), env.session.clone());
        async move { files.reveal(session, file).await }
    });
    gate.entered().await;
    env.go("/home").await.unwrap();
    gate.release();
    assert_eq!(bounded(revealing).await.unwrap(), Ok(None));
    assert_eq!(env.state().path, "/home");
}

#[tokio::test]
async fn a_dangling_link_is_revealed_and_kept() {
    let env = env().await;
    env.remote.put_link("/home/mock/dangling", "nowhere");
    env.open().await;
    env.go("/").await.unwrap();
    used(&env, &[(false, "/home/mock/dangling")]).await;
    let link = recent_id(&env, "/home/mock/dangling");
    let revealed = env.files.reveal(env.session.clone(), link.clone()).await;
    assert_eq!(revealed, landed(&env, Some("dangling"), None));
    assert_eq!(env.state().path, HOME);
    assert_eq!(found(&env.files, "dangling").len(), 1);
}

#[tokio::test]
async fn a_reveal_clears_the_filter_and_names_a_hidden_file_it_cannot_show() {
    let env = opened().await;
    used(&env, &[(false, "/home/mock/b.txt"), (false, "/home/mock/.hid")]).await;
    env.files.set_filter(env.session.clone(), "zzz".into());
    let revealed = env.files.reveal(env.session.clone(), recent_id(&env, "/home/mock/b.txt")).await;
    assert_eq!(env.state().filter, "");
    assert_eq!(revealed, landed(&env, Some("b.txt"), None));
    let revealed = env.files.reveal(env.session.clone(), recent_id(&env, "/home/mock/.hid")).await;
    assert_eq!(revealed, landed(&env, None, Some("files-reveal-hidden")));
    assert!(!env.state().show_hidden);
    env.files.set_show_hidden(true).await.unwrap();
    let revealed = env.files.reveal(env.session.clone(), recent_id(&env, "/home/mock/.hid")).await;
    assert_eq!(revealed, landed(&env, Some(".hid"), None));
}

#[test]
fn permissions_send_only_changed_regular_bits() {
    let listed = FileModes { mode: 0o644, mixed: 0o111 };
    assert_eq!(file_mode_state(listed, 0o400), Some(true));
    assert_eq!(file_mode_state(listed, 0o020), Some(false));
    for bit in [0o100, 0o010, 0o001] {
        assert_eq!(file_mode_state(listed, bit), None);
    }
    assert_eq!(file_mode_octal(listed), "---");
    let edited = file_mode_bit(listed, 0o020, true);
    assert_eq!(file_mode_change(listed, edited), FileModeChange { mask: 0o020, bits: 0o020 });
    let listed = edited;
    let edited = file_mode_bit(listed, 0o001, false);
    assert_eq!(file_mode_octal(edited), "--4");
    assert_eq!(file_mode_change(listed, edited), FileModeChange { mask: 1, bits: 0 });
    let listed = FileModes { mode: 0o664, mixed: 0 };
    assert_eq!(file_mode_octal(listed), "664");
    let edited = parse_file_mode("600".into()).unwrap();
    assert_eq!(file_mode_state(edited, 0o040), Some(false));
    assert_eq!(file_mode_octal(edited), "600");
    for invalid in ["68", "", "7777", "888", "+77", " 77", "７７７"] {
        assert_eq!(parse_file_mode(invalid.into()), None);
    }
    let edited = file_mode_bit(edited, 0o004, true);
    assert_eq!(file_mode_octal(edited), "604");
    assert_eq!(file_mode_change(listed, edited), FileModeChange { mask: 0o060, bits: 0 });

    let listed = FileModes { mode: 0o7644, mixed: 0o7001 };
    assert_eq!(file_mode_octal(listed), "64-");
    assert_eq!(file_mode_bit(listed, 1, true).mode, 0o7645);
    let edited = parse_file_mode("645".into()).unwrap();
    assert_eq!(file_mode_change(listed, edited), FileModeChange { mask: 1, bits: 1 });
}

#[tokio::test]
async fn focused_browser_tracks_ssh_and_relocates_byte_exact_names() {
    let env = opened().await;
    let f = &env.files;
    let first = f.focused_state(None);
    assert_eq!(first.session.as_ref(), Some(&env.session));
    let place = first.place.unwrap();
    assert_eq!(place.dir, HOME);
    let names = ["café", "cafe\u{301}"];
    for name in names {
        env.remote.put_file(&format!("{HOME}/{name}"), 1, TIME, 0o644);
    }
    env.refresh().await.unwrap();
    f.select_ids(place.clone(), vec![names[1].into(), names[0].into(), names[1].into(), ".hid".into()]);
    let old = f.focused_state(None);
    assert_eq!(old.selection.len(), 2);
    assert!(old.selection.iter().all(|id| names.contains(&id.as_str())));
    let rows = f.rows(env.session.clone(), 0, 100);
    assert_eq!(old.snapshot.revision, rows.revision);
    assert_eq!(
        old.indexes,
        f.locate(env.session.clone(), old.selection.clone())
            .indexes
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
    );
    for &i in &old.indexes {
        f.select_rows(place.clone(), rows.revision, vec![i]);
        assert_eq!(f.focused_state(None).selection, [rows.rows[i as usize].id.clone()]);
    }
    let selected = f.focused_state(None);
    env.remote.put_file(&format!("{HOME}/aaa"), 1, TIME, 0o644);
    env.refresh().await.unwrap();
    f.select_rows(place.clone(), rows.revision, vec![0]);
    let moved = f.focused_state(None);
    assert_eq!(moved.selection, selected.selection);
    assert_eq!(moved.indexes, [selected.indexes[0] + 1]);
    f.select_rows(place.clone(), moved.snapshot.revision, vec![0, u32::MAX]);
    assert!(f.focused_state(None).indexes.is_empty());
    f.select_ids(place.clone(), vec!["b.txt".into(), "a".into()]);
    f.set_filter(env.session.clone(), "b.txt".into());
    let filtered = f.focused_state(None);
    assert_eq!(filtered.selection, ["b.txt"]);
    assert_eq!(filtered.indexes, [0]);
    f.set_filter(env.session.clone(), String::new());
    assert_eq!(f.focused_state(None).selection, ["b.txt"]);
    env.rename("b.txt", "new.txt").await.unwrap();
    assert_eq!(f.focused_state(None).selection, ["new.txt"]);
    f.select_ids(place.clone(), vec!["a".into()]);
    env.go("a").await.unwrap();
    assert!(f.focused_state(None).selection.is_empty());
    env.go(HOME).await.unwrap();
    f.select_ids(place, vec!["a".into()]);
    assert!(f.focused_state(None).selection.is_empty());
    f.select_ids(f.focused_state(None).place.unwrap(), vec!["a".into()]);
    env.sessions.open_local();
    assert!(f.focused_state(None).session.is_none());
    env.sessions.focus(env.session.clone());
    assert_eq!(f.focused_state(None).session, Some(env.session.clone()));
    assert!(f.focused_state(None).selection.is_empty());
}

#[tokio::test]
async fn repeated_focus_reads_skip_the_published_selection() {
    let env = opened().await;
    for n in 0..1000 {
        env.remote.put_file(&format!("{HOME}/item{n}"), 1, TIME, 0o644);
    }
    env.refresh().await.unwrap();
    let f = &env.files;
    let head = f.focused_state(None);
    let selected = f.select_rows(head.place.unwrap(), head.snapshot.revision, (0..head.snapshot.shown).collect());
    assert!(selected.selection.len() >= 1000);
    for _ in 0..10 {
        let next = f.focused_state(Some(selected.selection_version));
        assert!(next.selection.is_empty() && next.indexes.is_empty());
    }
    assert_eq!(f.focused_state(None).indexes, selected.indexes);
}

#[tokio::test]
async fn successful_name_changes_select_the_result() {
    let env = opened().await;
    env.make_folder("new").await.unwrap();
    assert_eq!(env.files.focused_state(None).selection, ["new"]);
    env.rename("new", "renamed").await.unwrap();
    assert_eq!(env.files.focused_state(None).selection, ["renamed"]);
}

#[tokio::test]
async fn refresh_recovers_from_a_failed_first_open() {
    let env = env().await;
    env.mock
        .fail_next(method::OPEN_FILES, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
    env.open().await;
    assert_eq!(env.state().status, FilesStatus::Failed);
    assert!(env.state().path.is_empty());
    env.refresh().await.unwrap();
    assert_eq!(env.state().path, HOME);
}

#[tokio::test]
async fn failed_recent_lookups_reload_the_list() {
    let env = opened().await;
    let count = || env.calls(method::RECENT_PATHS).len();
    let before = count();
    assert!(env.files.recent_connection("missing".into()).is_err());
    env.settle().await;
    assert_eq!(count(), before + 1);
    assert!(env.files.reveal(env.session.clone(), "missing".into()).await.is_err());
    assert_eq!(count(), before + 2);
}

#[test]
fn file_subject_abbreviates_multiple_names() {
    assert_eq!(file_subject(vec!["a".into()]), "a");
    assert_eq!(
        file_subject(vec!["a".into(), "b".into()]),
        crate::i18n::label_count("ui-files-delete-count".into(), 2)
    );
}

#[test]
fn invalid_octal_retains_the_last_valid_boxes() {
    let first = edit_file_mode(FileModes { mode: 0o644, mixed: 0 }, "600".into());
    assert!(first.error.is_none());
    let bad = edit_file_mode(first.modes, "68".into());
    assert!(bad.error.is_some());
    assert_eq!(bad.modes.mode, 0o600);
}

#[tokio::test]
async fn a_silent_session_can_turn_on_the_integration_that_following_needs() {
    let env = opened().await;
    env.files.set_follow(false).await.unwrap();
    let prompt = env.files.follow_prompt(env.session.clone()).unwrap();
    assert!(!env.files.state(env.session.clone()).follow, "asking changes nothing");
    assert!(prompt.text.message.contains("bash"));
    env.files.enable_follow(prompt.connection.clone()).await.unwrap();
    let id = Uuid::parse_str(&prompt.connection).unwrap();
    assert_eq!(env.files.inner.hosts.profile(id, |profile| profile.options.shell_integration), Some(true));
    assert!(env.files.state(env.session.clone()).follow);
    let refused = env.files.follow_prompt(env.session.clone()).unwrap_err();
    assert!(matches!(refused, AppError::Failed { message } if message == crate::i18n::t("ui-files-follow-silent")));
}

#[tokio::test]
async fn turning_on_the_integration_of_one_host_leaves_the_directory_of_others() {
    let env = opened().await;
    assert!(env.state().follow);
    env.cwd(&["/home/mock/a"]).await;
    env.go(HOME).await.unwrap();
    let visit = env.state().visit;
    env.files.enable_follow(env.connection.to_string()).await.unwrap();
    env.settle().await;
    let now = env.state();
    assert!((now.path.as_str(), now.visit) == (HOME, visit) && now.opening.is_none());
}

#[tokio::test]
async fn a_windows_host_has_no_integration_to_turn_on_even_before_its_files_open() {
    let env = env().await;
    env.mock.set_windows(env.connection, true);
    let refused = env.files.follow_prompt(env.session.clone()).unwrap_err();
    assert!(matches!(refused, AppError::Failed { message } if message == crate::i18n::t("ui-files-follow-windows")));
}

#[tokio::test]
async fn drop_requires_an_enabled_upload_at_the_same_visit() {
    let env = opened().await;
    let mut place = env.files.focused_state(None).place.unwrap();
    let into = || Some("docs".to_owned());
    assert!(env.files.can_drop(place.clone(), None) && env.files.can_drop(place.clone(), into()));
    place.visit += 1;
    assert!(!env.files.can_drop(place.clone(), None) && !env.files.can_drop(place, into()));
}

#[tokio::test]
async fn only_the_drives_of_a_list_take_files() {
    let env = windows().await;
    for (path, listing, folder) in [(PROFILE, true, true), ("/C:", true, true), ("/", false, true)] {
        env.go(path).await.unwrap();
        let place = env.files.focused_state(None).place.unwrap();
        let drops = |into: Option<&str>| env.files.can_drop(place.clone(), into.map(str::to_owned));
        assert_eq!((drops(None), drops(Some("x"))), (listing, folder), "{path}");
    }
}

#[test]
fn active_filter_keeps_the_bar_open() {
    assert!(file_filter_shown(false, "abc".into()));
    assert!(file_filter_shown(true, String::new()));
    assert!(!file_filter_shown(false, String::new()));
}

#[tokio::test]
async fn a_form_refuses_a_target_that_left_the_list_since_it_opened() {
    for folder in [true, false] {
        let env = opened().await;
        env.remote.put_file("/home/mock/report", 1, TIME, 0o644);
        env.refresh().await.unwrap();
        let (files, session, form) = (&env.files, &env.session, env.state());
        env.remote.remove("/home/mock/report");
        env.refresh().await.unwrap();
        if folder {
            env.remote.put_dir("/home/mock/report");
            env.remote.put_file("/home/mock/report/inner", 1, TIME, 0o644);
        } else {
            env.remote.put_file("/home/mock/report", 9, TIME + 1, 0o600);
        }
        env.refresh().await.unwrap();
        assert_eq!(env.state().visit, form.visit);
        let at = || (session.clone(), HOME.to_owned(), form.visit, form.revision, Env::picked(&["b.txt", "report"]));
        let (s, d, v, r, rows) = at();
        assert_eq!(files.delete(s, d, v, r, rows).await, failure("files-list-changed"), "{folder}");
        let (s, d, v, r, rows) = at();
        assert_eq!(
            files.move_entries(s, d, v, r, rows, "a".into()).await,
            failure("files-list-changed"),
            "{folder}"
        );
        let mode = files.set_mode(env.place(form.visit), form.revision, Env::picked(&["b.txt", "report"]), 0o100, 0o100);
        assert_eq!(mode.await, failure("files-list-changed"), "{folder}");
        let rename = files.rename(session.clone(), HOME.into(), form.visit, form.revision, "report".into(), "other".into());
        assert_eq!(rename.await, failure("files-list-changed"), "{folder}");
        assert!(env.writes().is_empty(), "{folder}");
        let kept = files.move_entries(session.clone(), HOME.into(), form.visit, form.revision, Env::picked(&["b.txt"]), "a".into());
        assert_eq!(kept.await, Ok(vec![]), "{folder}");
        env.delete(&["report"]).await.unwrap();
    }
}

#[tokio::test]
async fn a_late_name_change_keeps_what_was_selected_meanwhile() {
    for (case, selected) in [("cancelled", &["A9"][..]), ("picked", &["a"][..]), ("named again", &["second"][..])] {
        let env = opened().await;
        let f = &env.files;
        let place = f.focused_state(None).place.unwrap();
        f.select_ids(place.clone(), vec!["A9".into()]);
        let gate = env.mock.gate(method::FILES_MAKE_DIR, 1);
        let late = tokio::spawn({
            let (f, place) = (f.clone(), place.clone());
            async move { f.make_folder(place.session, place.dir, place.visit, "first".into()).await }
        });
        gate.entered().await;
        match case {
            "cancelled" => f.cancel_naming(),
            "picked" => drop(f.select_ids(place, vec!["a".into()])),
            _ => env.make_folder("second").await.unwrap(),
        }
        gate.release();
        late.await.unwrap().unwrap();
        assert!(env.names().contains(&"first".to_owned()), "{case}");
        assert_eq!(f.focused_state(None).selection, selected, "{case}");
    }
}

#[tokio::test]
async fn a_failed_retry_shows_the_latest_reason() {
    let env = env().await;
    let refuse = |error| env.mock.fail_next(method::FILES_LIST, BackendError::File(FileError::Remote(error)));
    refuse(SftpError::PermissionDenied);
    env.open().await;
    let shown = || (env.state().status, env.state().path, env.state().error);
    let failed = |id| (FilesStatus::Failed, HOME.to_owned(), Some(Text::new(id).render("en")));
    assert_eq!(shown(), failed("error-file-permission"));
    refuse(SftpError::NotFound);
    env.refresh().await.unwrap();
    assert_eq!(shown(), failed("error-file-not-found"));
    refuse(SftpError::PermissionDenied);
    assert_eq!(env.go("/home/mock/a").await, failure("error-file-permission"));
    assert_eq!(shown(), failed("error-file-not-found"));
    env.refresh().await.unwrap();
    assert_eq!(env.state().status, FilesStatus::Ready);
}

const PROFILE: &str = "/C:/Users/me";

async fn windows() -> Env {
    let env = env().await;
    env.remote.windows(true);
    env.remote.set_home(PROFILE);
    env.remote.put_dir("/C:/Users/me/docs");
    env.remote.put_file("/C:/Users/me/a.txt", 1, TIME, 0o644);
    env.open().await;
    env
}

#[tokio::test]
async fn going_to_a_drive_path() {
    let env = windows().await;
    let state = env.state();
    assert_eq!((state.path.as_str(), state.windows), (PROFILE, true));
    for (typed, path) in [
        (r"C:\Users\me\docs", "/C:/Users/me/docs"),
        ("C:/Users", "/C:/Users"),
        ("/C:/Users/me", PROFILE),
        ("docs", "/C:/Users/me/docs"),
        (r"~\docs", "/C:/Users/me/docs"),
        (r"C:\", "/C:"),
    ] {
        env.go(typed).await.unwrap();
        assert_eq!(env.state().path, path, "{typed}");
    }
    assert_eq!(env.go("C:a").await, failure("error-file-invalid"));
    assert_eq!(env.state().path, "/C:");
}

#[tokio::test]
async fn the_parent_of_a_drive_is_the_drive_list() {
    let env = windows().await;
    for path in ["/C:/Users", "/C:", "/"] {
        env.up().await.unwrap();
        assert_eq!(env.state().path, path);
    }
    assert!(env.enter("C:").await.unwrap());
    assert_eq!(env.state().path, "/C:");
}

#[tokio::test]
async fn copied_windows_paths_are_native() {
    let env = windows().await;
    let rows = vec!["docs".to_owned(), "a.txt".to_owned()];
    let copied = env.files.copy_paths(env.session.clone(), PROFILE.into(), env.state().visit, rows);
    assert_eq!(copied.unwrap(), "C:\\Users\\me\\docs\nC:\\Users\\me\\a.txt");
}

#[tokio::test]
async fn a_colon_in_a_windows_name_is_refused() {
    let env = windows().await;
    let before = env.remote.names(PROFILE);
    let state = env.state();
    let (session, dir) = (env.session.clone(), PROFILE.to_owned());
    let made = env.files.make_folder(session.clone(), dir.clone(), state.visit, "a:b".into()).await;
    assert_eq!(made, failure("error-file-invalid"));
    let state = env.state();
    let renamed = env.files.rename(session, dir, state.visit, state.revision, "a.txt".into(), r"a\b".into()).await;
    assert_eq!(renamed, failure("error-file-invalid"));
    assert_eq!(env.remote.names(PROFILE), before);
}

#[tokio::test]
async fn drives_and_their_list_cannot_be_changed() {
    let env = windows().await;
    env.remote.put_dir("/D:/data");
    let refused = || failure::<()>("error-file-invalid");
    let to_root = env.files.move_entries(
        env.session.clone(),
        PROFILE.into(),
        env.state().visit,
        env.state().revision,
        vec!["a.txt".into()],
        "/".into(),
    );
    assert_eq!(to_root.await.map(drop), refused());
    env.go("/").await.unwrap();
    let at = || {
        let FilesSnapshot { visit, revision, .. } = env.state();
        (env.session.clone(), "/".to_owned(), visit, revision)
    };
    let drives = || vec!["C:".to_owned(), "D:".to_owned()];
    let (session, dir, visit, revision) = at();
    assert_eq!(env.files.delete(session, dir, visit, revision, drives()).await, refused());
    let (session, dir, visit, revision) = at();
    assert_eq!(
        env.files
            .move_entries(session, dir, visit, revision, vec!["D:".into()], "/C:/Users".into())
            .await
            .map(drop),
        refused()
    );
    let (session, dir, visit, revision) = at();
    assert_eq!(
        env.files.set_mode(FilesPlace { session, dir, visit }, revision, drives(), 0o700, 0o700).await,
        refused()
    );
    let (session, dir, visit, revision) = at();
    assert_eq!(env.files.rename(session, dir, visit, revision, "D:".into(), "E".into()).await, refused());
    let (session, dir, visit, _) = at();
    assert_eq!(env.files.make_folder(session, dir, visit, "new".into()).await, refused());
    assert_eq!(env.writes(), Vec::<String>::new());
    assert_eq!(
        (env.remote.names("/").join(" "), env.remote.names("/D:").join(" ")),
        ("C: D: home".into(), "data".into())
    );
    let (session, dir, visit, _) = at();
    assert_eq!(env.files.place(&session, &dir, visit, None).map(drop), refused());
    assert_eq!(env.files.place(&session, &dir, visit, Some("D:")).unwrap().dir, "/D:");
    assert_eq!(menu(&env, "/", visit, &[]), items(&[false, false, true]));
    assert_eq!(
        menu(&env, "/", visit, &["D:"]),
        items(&[true, false, true, true, false, false, false, false, false, false, true])
    );
    env.go("/D:").await.unwrap();
    assert_eq!(
        menu(&env, "/D:", env.state().visit, &["data"]),
        items(&[true, false, true, true, true, true, true, true, true, true, true])
    );
}

#[tokio::test]
async fn a_linux_folder_named_like_a_drive_can_be_deleted() {
    let env = opened().await;
    env.remote.put_dir("/C:/data");
    env.go("/").await.unwrap();
    let FilesSnapshot { visit, revision, .. } = env.state();
    env.files
        .delete(env.session.clone(), "/".into(), visit, revision, vec!["C:".into()])
        .await
        .unwrap();
    assert!(!env.remote.names("/").contains(&"C:".to_owned()));
}
