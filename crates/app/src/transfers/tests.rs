use super::row::speed;
use super::*;
use crate::app::{AppError, app_error};
use crate::backend::mock::{MockScenario, MockTransfer, method};
use crate::backend::{Backend, BackendError, LocalEntry};
use crate::errors::file_error_text;
use crate::format;
use crate::i18n::{self, Arg, Text};
use crate::testing::{Recorder, make, settle, tick};
use rokan_core::connections::{ConnectionDraft, ConnectionOptions, ENCODINGS, SecretChange};
use rokan_core::ssh::{
    Direction, Discarded, Disconnect, Entry, FileError, Kind, ManagerError, Metadata, SessionEvent, SftpError, TransferEvent, Tree, TreeEntry,
};
use rokan_core::zone;
use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use uuid::Uuid;

pub(super) const HOME: &str = "/home/mock";
pub(super) const TIME: u64 = 1_700_000_000;
const FIVE: [&str; 5] = ["/l/1.bin", "/l/2.bin", "/l/3.bin", "/l/4.bin", "/l/5.bin"];

pub(crate) type Env = crate::testing::Env<Fixture>;

pub(crate) struct Fixture {
    pub(crate) transfers: Arc<Transfers>,
    pub(super) connection: Uuid,
    pub(super) session: String,
}

pub(crate) async fn env() -> Env {
    let (app, mock, rec) = make(MockScenario::Populated { connections: 2, groups: 0 }).await;
    let connection = mock.connections().await.unwrap()[0].id;
    let remote = mock.remote(connection);
    remote.put_file("/home/mock/b.txt", 20, TIME, 0o644);
    remote.put_file("/home/mock/big.bin", 1000, TIME, 0o644);
    remote.put_other("/home/mock/sp");
    remote.put_dir("/home/mock/sub");
    for (link, to) in [("lf", "b.txt"), ("ld", "sub"), ("lp", "sp"), ("lx", "nowhere")] {
        remote.put_link(&format!("{HOME}/{link}"), to);
    }
    for path in std::iter::once("/l/a.bin").chain(FIVE) {
        mock.set_local(path.into(), local(Kind::File));
    }
    let session = app.sessions().connect(connection.to_string());
    settle(&app).await;
    app.files().open(session.clone()).await.unwrap();
    assert_eq!(app.files().state(session.clone()).path, HOME);
    Env {
        fixture: Fixture {
            transfers: app.transfers(),
            connection,
            session,
        },
        app,
        mock,
        rec,
    }
}

impl Env {
    pub(crate) async fn upload(&self, paths: &[&str], into: Option<&str>) -> Result<(), AppError> {
        let paths = paths.iter().map(|path| (*path).to_owned()).collect();
        let done = self
            .transfers
            .upload(self.session.clone(), HOME.into(), self.visit(), paths, into.map(Into::into))
            .await;
        self.settle().await;
        done
    }

    async fn download(&self, dir: &str, rows: &[&str], to: &str) -> Result<(), AppError> {
        let rows = rows.iter().map(|row| (*row).to_owned()).collect();
        let done = self.transfers.download(self.session.clone(), dir.into(), self.visit(), rows, to.into()).await;
        self.settle().await;
        done
    }

    pub(crate) async fn download_to(&self, row: &str, local: &str) -> Result<String, AppError> {
        let done = self
            .transfers
            .download_to(self.session.clone(), HOME.into(), self.visit(), row.into(), local.into())
            .await;
        self.settle().await;
        done
    }

    async fn settled(&self, id: &str) -> TransferEnd {
        tokio::time::timeout(Duration::from_secs(10), self.transfers.settled(id.into()))
            .await
            .expect("the row settled")
    }

    async fn send(&self, session: &str, paths: &[&str]) -> Result<String, AppError> {
        let paths = paths.iter().map(|path| (*path).to_owned()).collect();
        let sent = tokio::time::timeout(Duration::from_secs(10), self.transfers.send(session.into(), self.epoch(session), paths)).await;
        self.settle().await;
        sent.expect("the send returned")
    }

    async fn sending(&self, session: &str, paths: &[&str]) -> JoinHandle<Result<String, AppError>> {
        let rows = self.transfers.state().rows.len() + paths.len();
        let (transfers, session) = (self.transfers.clone(), session.to_owned());
        let paths = paths.iter().map(|path| (*path).to_owned()).collect();
        let epoch = self.epoch(&session);
        let task = tokio::spawn(async move { transfers.send(session, epoch, paths).await });
        let queued = |_: &Recorder| self.transfers.state().rows.len() >= rows;
        tokio::time::timeout(Duration::from_secs(10), self.rec.until(queued))
            .await
            .expect("the send queued its rows");
        self.settle().await;
        task
    }

    fn epoch(&self, session: &str) -> u64 {
        self.app.files().remote(session).map_or(0, |remote| remote.epoch)
    }

    pub(super) fn visit(&self) -> u64 {
        self.app.files().state(self.session.clone()).visit
    }

    pub(super) async fn listed_anew(&self, visit: u64) {
        let files = self.app.files();
        let shown = |_: &Recorder| {
            let state = files.state(self.session.clone());
            state.actionable && state.path == HOME && state.visit != visit
        };
        tokio::time::timeout(Duration::from_secs(10), self.rec.until(shown))
            .await
            .expect("a new listing of the home folder");
    }

    pub(super) async fn set_parallel(&self, files: u32) {
        self.transfers.set_parallel(files).await.unwrap();
        self.settle().await;
    }

    pub(crate) async fn set_conflict(&self, policy: ConflictPolicy) {
        self.transfers.set_conflict(policy).await.unwrap();
        self.settle().await;
    }

    fn states(&self) -> Vec<TransferState> {
        self.transfers.state().rows.into_iter().map(|row| row.state).collect()
    }

    pub(super) async fn finish(&self, link: &MockTransfer, result: Result<(), FileError>) {
        finish(link, result);
        self.settle().await;
    }

    pub(super) fn calls_of(&self, method: &str) -> u32 {
        self.mock.calls().iter().filter(|call| call.split(' ').next() == Some(method)).count() as u32
    }
}

fn local(kind: Kind) -> LocalEntry {
    LocalEntry {
        kind,
        link: false,
        size: 1000,
        modified: None,
        nanos: 0,
    }
}

async fn uploading() -> (Env, Arc<MockTransfer>) {
    let env = env().await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    let link = links(&env)[0].clone();
    (env, link)
}

fn row(env: &Env, i: usize) -> TransferRow {
    env.transfers.state().rows[i].clone()
}

pub(crate) fn links(env: &Env) -> Vec<Arc<MockTransfer>> {
    env.mock.transfer_links()
}

pub(crate) fn finish(link: &MockTransfer, result: Result<(), FileError>) {
    link.emit(TransferEvent::Finished(result));
}

pub(super) fn started(total: u64, offset: u64, discarded: Option<Discarded>) -> TransferEvent {
    TransferEvent::Started { total, offset, discarded }
}

fn text(id: &'static str) -> String {
    Text::new(id).render(&i18n::current())
}

pub(super) fn failure<T>(id: &'static str) -> Result<T, AppError> {
    Err(app_error(&Text::new(id)))
}

pub(super) fn named<T>(id: &'static str, name: &str) -> Result<T, AppError> {
    Err(app_error(&Text::new(id).arg("name", Arg::Str(name.into()))))
}

#[tokio::test]
async fn a_finished_upload_refreshes_the_folder_it_landed_in() {
    let env = env().await;
    let files = env.app.files();
    let remote = env.mock.remote(env.connection);
    let names = || files.rows(env.session.clone(), 0, 100).rows.into_iter().map(|row| row.name).collect::<Vec<_>>();
    let lists = || env.calls_of(method::FILES_LIST);
    env.upload(&["/l/a.bin"], None).await.unwrap();
    remote.put_file("/home/mock/a.bin", 1000, TIME, 0o644);
    env.finish(&links(&env)[0], Ok(())).await;
    assert!(names().contains(&"a.bin".to_owned()), "{:?}", names());

    put_folder(&env, "/l/site", site());
    env.upload(&["/l/site"], None).await.unwrap();
    assert!(names().contains(&"site".to_owned()), "{:?}", names());

    env.upload(&["/l/1.bin"], None).await.unwrap();
    files.go(env.session.clone(), "/home/mock/sub".into()).await.unwrap();
    let before = lists();
    for link in &links(&env)[1..] {
        finish(link, Ok(()));
    }
    env.settle().await;
    assert_eq!((env.states(), lists()), (vec![TransferState::Done; 3], before));

    files.go(env.session.clone(), HOME.into()).await.unwrap();
    env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap();
    let before = lists();
    env.finish(&links(&env)[4], Ok(())).await;
    assert_eq!((row(&env, 0).state, lists()), (TransferState::Done, before));
}

#[tokio::test]
async fn a_download_targets_the_chosen_folder() {
    let env = env().await;
    env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap();
    let request = links(&env)[0].request.clone();
    assert_eq!(
        (request.direction, request.remote.as_str(), request.local.as_path()),
        (Direction::Download, "/home/mock/b.txt", Path::new("/tmp/dl/b.txt"))
    );
    let first = row(&env, 0);
    assert_eq!(
        (first.direction, first.name.as_str(), first.from.as_str(), first.to.as_str()),
        (TransferDirection::Download, "b.txt", "/home/mock/", "/tmp/dl/")
    );
    let under_home = env.mock.home().join("dl");
    env.download(HOME, &["big.bin"], &under_home.to_string_lossy()).await.unwrap();
    assert_eq!(row(&env, 1).to, "~/dl/");

    assert_eq!(env.download(HOME, &["b.txt"], "dl").await, failure("error-file-invalid"));
    assert_eq!(env.download("/home", &["b.txt"], "/tmp/dl").await, failure("files-list-changed"));
    assert_eq!(env.download(HOME, &["nope"], "/tmp/dl").await, failure("files-list-changed"));
    assert_eq!((env.transfers.state().rows.len(), links(&env).len()), (2, 2));
}

#[tokio::test]
async fn transfers_refuse_an_earlier_visit() {
    for name in ["upload", "directory", "explicit path"] {
        let env = env().await;
        let (files, visit) = (env.app.files(), env.visit());
        let session = env.session.clone();
        if name == "upload" {
            env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
            env.settle().await;
            env.mock.emit_session(0, SessionEvent::Reconnected);
        } else {
            files.go(session.clone(), format!("{HOME}/sub")).await.unwrap();
            files.go(session.clone(), HOME.into()).await.unwrap();
        }
        env.listed_anew(visit).await;
        let done = match name {
            "upload" => env.transfers.upload(session, HOME.into(), visit, vec!["/l/a.bin".into()], None).await,
            "directory" => {
                env.transfers
                    .download(session, HOME.into(), visit, vec!["b.txt".into()], "/tmp/dl".into())
                    .await
            }
            _ => env
                .transfers
                .download_to(session, HOME.into(), visit, "b.txt".into(), "/l/dropped/b.txt".into())
                .await
                .map(drop),
        };
        env.settle().await;
        assert_eq!(done, failure("files-list-changed"), "{name}");
        assert!(env.transfers.state().rows.is_empty() && links(&env).is_empty(), "{name}");
        match name {
            "upload" => env.upload(&["/l/a.bin"], None).await.unwrap(),
            "directory" => env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap(),
            _ => continue,
        }
        assert_eq!(env.transfers.state().rows.len(), 1, "{name}");
    }
}

#[tokio::test]
async fn a_link_is_checked_before_it_is_queued() {
    let env = env().await;
    env.download(HOME, &["lf"], "/tmp/dl").await.unwrap();
    assert_eq!(links(&env)[0].request.remote, "/home/mock/lf");
    assert_eq!(env.download(HOME, &["ld"], "/tmp/dl").await, named("transfer-folder-link", "ld"));
    assert_eq!(env.download(HOME, &["lp"], "/tmp/dl").await, named("files-special", "lp"));
    assert_eq!(env.download(HOME, &["sp"], "/tmp/dl").await, named("files-special", "sp"));
    assert_eq!(env.download(HOME, &["lx"], "/tmp/dl").await, failure("error-file-not-found"));
    assert_eq!(env.download(HOME, &["b.txt", "ld"], "/tmp/dl").await, named("transfer-folder-link", "ld"));
    assert_eq!((env.transfers.state().rows.len(), links(&env).len()), (1, 1));

    env.mock.set_local("/l/dev".into(), local(Kind::Other));
    assert_eq!(env.upload(&["/l/dev"], None).await, failure("error-file-not-a-file"));
    assert_eq!(env.upload(&["/l/a.bin"], Some("b.txt")).await, failure("files-list-changed"));
    assert_eq!((env.transfers.state().rows.len(), links(&env).len()), (1, 1));
}

#[tokio::test]
async fn a_transfer_carries_the_route_it_was_browsed_on() {
    let env = env().await;
    let route = env.mock.open_files(env.connection, false, None).await.unwrap().route();
    env.mock.remote(env.connection).set_route(1);
    env.upload(&["/l/a.bin"], None).await.unwrap();
    assert_eq!(links(&env)[0].request.route, Some(route.clone()));
    env.finish(&links(&env)[0], Err(FileError::Remote(SftpError::Closed))).await;
    env.transfers.retry(row(&env, 0).id).unwrap();
    env.settle().await;
    assert_eq!(links(&env)[1].request.route, Some(route));
}

#[tokio::test]
async fn the_rate_limit_is_saved_and_handed_to_the_engine() {
    let env = env().await;
    assert_eq!((env.transfers.state().rate, env.mock.transfer_limit()), (0, 0));
    env.transfers.set_rate(10).await.unwrap();
    assert_eq!((env.transfers.state().rate, env.mock.transfer_limit()), (10, 10 * 1024 * 1024));
    let saved: serde_json::Value = serde_json::from_slice(&env.mock.settings().unwrap()).unwrap();
    assert_eq!(saved["transfer_rate"].as_u64(), Some(10));
    env.transfers.set_rate(0).await.unwrap();
    assert_eq!((env.transfers.state().rate, env.mock.transfer_limit()), (0, 0));
}

#[tokio::test]
async fn parallel_limit_counts_running_files_without_interrupting_them() {
    use TransferState::{Done, Queued, Running};
    let env = env().await;
    env.upload(&FIVE, None).await.unwrap();
    assert_eq!(links(&env).len(), 3);
    assert_eq!(env.states(), [Running, Running, Running, Queued, Queued]);
    env.finish(&links(&env)[0], Ok(())).await;
    assert_eq!(env.states(), [Running, Running, Running, Queued, Done]);
    assert_eq!(links(&env)[3].request.remote, "/home/mock/4.bin");
    env.set_parallel(1).await;
    assert!(links(&env)[1..].iter().all(|link| link.stops().is_empty()));
    assert_eq!(env.transfers.state().parallel, 1);
    for i in [1, 2] {
        finish(&links(&env)[i], Ok(()));
    }
    env.settle().await;
    assert_eq!((links(&env).len(), env.states()[..2].to_vec()), (4, vec![Running, Queued]));
    env.finish(&links(&env)[3], Ok(())).await;
    assert_eq!((links(&env).len(), env.states()[0]), (5, Running));

    env.set_parallel(9).await;
    assert_eq!(env.transfers.state().parallel, 6);
    let saved: serde_json::Value = serde_json::from_slice(&env.mock.settings().unwrap()).unwrap();
    assert_eq!(saved["transfer_parallel"].as_u64(), Some(6));
    env.set_parallel(0).await;
    assert_eq!(env.transfers.state().parallel, 1);

    let env = self::env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..3], None).await.unwrap();
    assert_eq!(links(&env).len(), 1);
    env.set_parallel(3).await;
    assert_eq!((links(&env).len(), env.states()), (3, vec![Running; 3]));
}

#[tokio::test]
async fn a_failed_transfer_can_be_retried_in_place() {
    use TransferState::{Failed, Running};
    let env = env().await;
    env.upload(&FIVE[..2], None).await.unwrap();
    let first = ids(&env.transfers.state());
    env.finish(&links(&env)[0], refused_file()).await;
    let failed = find(&env, &first[0]);
    assert_eq!((failed.state, failed.status.as_str()), (Failed, text("error-file-permission").as_str()));
    assert_eq!(env.transfers.state().unfinished, 1);

    env.transfers.retry(failed.id.clone()).unwrap();
    env.settle().await;
    assert_eq!(links(&env).len(), 3);
    assert_ne!(links(&env)[2].request.id, links(&env)[0].request.id);
    assert_eq!(links(&env)[2].request.remote, links(&env)[0].request.remote);
    assert_eq!((find(&env, &failed.id).state, env.states()), (Running, vec![Running, Running]));

    let revision = env.transfers.state().revision;
    env.transfers.retry(first[1].clone()).unwrap();
    env.settle().await;
    assert_eq!((links(&env).len(), env.transfers.state().revision), (3, revision));
    assert_eq!(env.transfers.retry("nope".into()), failure("transfer-not-found"));

    let lost = FileError::Connection(ManagerError::Locked);
    let message = file_error_text(&lost).render(&i18n::current());
    env.finish(&links(&env)[2], Err(lost)).await;
    let again = find(&env, &failed.id);
    assert_eq!((again.state, again.status), (Failed, message));
    env.transfers.retry(failed.id).unwrap();
    env.settle().await;
    assert_eq!((links(&env).len(), env.states()), (4, vec![Running, Running]));
}

#[tokio::test]
async fn a_batch_ends_once_every_row_ended() {
    let env = env().await;
    env.upload(&FIVE[..4], None).await.unwrap();
    let rows = ids(&env.transfers.state());
    env.finish(&links(&env)[0], Ok(())).await;
    let done = env.transfers.detail(rows[0].clone()).unwrap();
    assert_eq!((done.files, done.finished, done.verified), (1, 1, false));
    assert!(done.skipped.is_empty() && done.failures.is_empty());
    env.transfers.clear_finished();
    env.transfers.remove(rows[1].clone());
    env.finish(&links(&env)[2], refused_file()).await;
    let failed = env.transfers.detail(rows[2].clone()).unwrap();
    assert_eq!((failed.files, failed.finished, failed.verified), (1, 0, false));
    assert_eq!(failed.failures, [issue("3.bin", "error-file-permission")]);
    assert_eq!(env.transfers.detail("nope".into()), None);
    assert_eq!(env.transfers.state().batch, None);
    env.finish(&links(&env)[3], Ok(())).await;
    let ended = env.transfers.state().batch.expect("the batch ended");
    assert_eq!((ended.completed, ended.failed), (2, 1));
    let diff = || env.app.notice_diff(crate::app::NoticeSource::Batch, false);
    let notice = &diff().post[0];
    assert_eq!(
        (notice.id.as_str(), notice.serial, notice.body.as_str()),
        ("transfers-done", ended.serial, "2 completed, 1 failed")
    );
    assert_eq!(notice.title, crate::i18n::t("ui-nav-transfers"));
    assert!(notice.subtitle.is_empty());
    env.set_parallel(2).await;
    assert_eq!(env.transfers.state().batch, Some(ended));

    env.transfers.retry(rows[2].clone()).unwrap();
    env.settle().await;
    assert_eq!(env.transfers.state().batch, Some(ended));
    env.finish(&links(&env)[4], Ok(())).await;
    let again = env.transfers.state().batch.expect("the retry ended");
    assert_eq!((again.completed, again.failed), (1, 0));
    assert!(again.serial > ended.serial);
    assert_eq!(diff().post[0].body, "1 completed");
}

#[tokio::test]
async fn cancelled_batches_ignore_late_events_and_shutdown() {
    let env = env().await;
    env.upload(&FIVE[..1], None).await.unwrap();
    let link = links(&env)[0].clone();
    env.transfers.remove(row(&env, 0).id);
    env.settle().await;
    env.finish(&link, Ok(())).await;
    link.emit(started(1000, 0, None));
    env.settle().await;
    assert!(env.transfers.state().rows.is_empty());
    assert_eq!(link.stops(), [false]);
    assert_eq!(env.transfers.state().batch, None);

    env.upload(&FIVE[1..3], None).await.unwrap();
    env.finish(&links(&env)[1], Ok(())).await;
    env.transfers.close_all();
    env.settle().await;
    assert_eq!(env.transfers.state().batch, None);
}

#[tokio::test]
async fn reconnecting_verifying_and_notes() {
    use TransferState::{Reconnecting, Running, Verifying};
    let env = env().await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    let (env, link) = (&env, links(&env)[0].clone());
    let shown = |event: TransferEvent| {
        link.emit(event);
        async move {
            env.settle().await;
            let row = row(env, 0);
            assert_eq!(row.actions, [TransferAction::Pause, TransferAction::Remove, TransferAction::CopyRemotePath]);
            (row.state, row.status, row.note)
        }
    };
    let reconnecting = (Reconnecting, text("transfer-status-reconnecting"), String::new());
    let lost = SessionEvent::Disconnected(Disconnect::KeepaliveTimeout);
    assert_eq!(shown(TransferEvent::Session(lost)).await, reconnecting);
    assert_eq!(
        shown(TransferEvent::Session(SessionEvent::Reconnected)).await,
        (Running, String::new(), String::new())
    );
    let retrying = SessionEvent::Reconnecting {
        attempt: 1,
        delay: Duration::from_secs(1),
    };
    assert_eq!(shown(TransferEvent::Session(retrying)).await, reconnecting);
    assert_eq!(shown(TransferEvent::Session(SessionEvent::Reconnected)).await.0, Running);
    let verifying = (Verifying, text("transfer-status-verifying"), String::new());
    assert_eq!(shown(TransferEvent::Verifying).await, verifying);

    let resumed = Text::new("transfer-note-resumed").arg("size", Arg::Str(format::bytes(4096)));
    assert_eq!(shown(started(10_000, 4096, None)).await.2, resumed.render(&i18n::current()));
    let verified = || env.transfers.detail(row(env, 0).id).unwrap().verified;
    assert!(verified());
    let restarted = shown(started(10_000, 0, Some(Discarded::Unverifiable))).await.2;
    assert_eq!(restarted, text("transfer-note-restarted-unverifiable"));
    assert!(!verified());
    let restarted = shown(started(10_000, 0, Some(Discarded::Mismatch))).await.2;
    assert_eq!(restarted, text("transfer-note-restarted-mismatch"));
    assert_eq!(shown(started(10_000, 0, None)).await.2, "");
}

#[tokio::test]
async fn removing_a_row_discards_only_what_its_attempts_left() {
    let env = env().await;
    env.upload(&FIVE[..4], None).await.unwrap();
    let ids = ids(&env.transfers.state());
    let link = |i: usize| links(&env)[i].clone();

    env.transfers.remove(ids[3].clone());
    env.settle().await;
    assert!(env.mock.discards().is_empty());

    link(0).emit(started(1000, 0, None));
    env.finish(&link(0), refused_file()).await;
    env.transfers.remove(ids[0].clone());
    env.settle().await;
    assert_eq!(env.mock.discards(), [link(0).request.clone()]);

    env.finish(&link(1), Err(FileError::Exists)).await;
    env.transfers.remove(ids[1].clone());
    env.settle().await;
    assert_eq!(env.mock.discards().len(), 1);

    link(2).emit(started(1000, 0, None));
    env.finish(&link(2), refused_file()).await;
    env.transfers.retry(ids[2].clone()).unwrap();
    env.settle().await;
    env.finish(&link(3), Ok(())).await;
    assert_eq!(row(&env, 0).state, TransferState::Done);
    env.transfers.remove(ids[2].clone());
    env.settle().await;
    assert_eq!(env.mock.discards().len(), 1);

    env.upload(&["/l/5.bin"], None).await.unwrap();
    let stopping = env.mock.gate(method::STOP_TRANSFER, env.calls_of(method::STOP_TRANSFER) + 1);
    link(4).emit(started(1000, 0, None));
    finish(&link(4), refused_file());
    stopping.entered().await;
    env.transfers.remove(row(&env, 0).id);
    stopping.release();
    env.settle().await;
    assert_eq!(link(4).stops(), [true]);
    assert_eq!(env.mock.discards(), [link(0).request.clone(), link(4).request.clone()]);

    env.upload(&["/l/5.bin"], None).await.unwrap();
    link(5).emit(started(1000, 0, None));
    finish(&link(5), refused_file());
    env.transfers.remove(row(&env, 0).id);
    env.settle().await;
    assert_eq!(link(5).stops(), [true]);
    assert_eq!(env.mock.discards()[2..], [link(5).request.clone()]);
}

#[tokio::test]
async fn shutdown_stops_every_transfer() {
    use TransferState::{Failed, Queued, Running};
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..1], None).await.unwrap();
    let failed = links(&env)[0].clone();
    failed.emit(started(1000, 0, None));
    env.finish(&failed, refused_file()).await;
    env.upload(&FIVE[1..3], None).await.unwrap();
    assert_eq!(env.states(), [Running, Queued, Failed]);

    let app = env.app.clone();
    tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
    assert_eq!((links(&env).len(), links(&env)[1].stops()), (2, vec![false]));
    assert_eq!(env.mock.discards(), std::slice::from_ref(&failed.request));
    assert!(env.transfers.state().rows.is_empty());
    assert!(env.upload(&FIVE[3..], None).await.is_err());
}

#[tokio::test]
async fn shutdown_gives_up_on_a_stop_that_hangs() {
    let env = env().await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    let gate = env.mock.gate(method::STOP_TRANSFER, 1);
    let (app, begun) = (env.app.clone(), Instant::now());
    let shut = tokio::task::spawn_blocking(move || app.shutdown());
    tokio::time::timeout(Duration::from_secs(3), shut).await.expect("shutdown returned").unwrap();
    assert!(begun.elapsed() < Duration::from_secs(3));
    gate.entered().await;
}

#[tokio::test]
async fn download_to_targets_the_chosen_file_or_folder() {
    for (name, target, relative) in [("b.txt", "/l/dropped/b 2.txt", ""), ("sub", "/l/dropped/renamed", "d/x")] {
        let env = env().await;
        let folder = name == "sub";
        if folder {
            env.mock.remote(env.connection).put_file("/home/mock/sub/d/x", 10, TIME, 0o644);
        }
        let id = env.download_to(name, target).await.unwrap();
        let shown = find(&env, &id);
        assert_eq!(env.transfers.local_path(id), target, "{name}");
        let target = Path::new(target);
        if folder {
            assert!(shown.folder, "{name}");
            assert_eq!(env.mock.local_dirs(), [target.to_owned(), target.join("d")], "{name}");
        } else {
            let parent = super::shown(Path::new("/l/dropped"), &env.mock.home(), std::path::MAIN_SEPARATOR);
            assert_eq!((shown.name.as_str(), shown.to), ("b.txt", parent), "{name}");
        }
        assert_eq!(links(&env)[0].request.local, target.join(relative), "{name}");
    }
}

#[tokio::test]
async fn a_download_to_a_relative_or_bare_path_is_refused() {
    let env = env().await;
    for path in ["b.txt", "/", "/l/dropped/b.txt/.", "/l/dropped/b.txt/"] {
        assert_eq!(env.download_to("b.txt", path).await, failure("error-file-invalid"), "{path}");
    }
    assert!(env.transfers.state().rows.is_empty() && links(&env).is_empty());
}

#[tokio::test]
async fn settled_reports_each_download_outcome_and_consumes_cleared_results() {
    let env = env().await;
    env.set_conflict(ConflictPolicy::Skip).await;

    let id = env.download_to("b.txt", "/l/0/b.txt").await.unwrap();
    let mut waiting = pin!(env.transfers.settled(id));
    assert!(pending(waiting.as_mut()).await);
    finish(&links(&env)[0], Ok(()));
    let end = tokio::time::timeout(Duration::from_secs(10), waiting).await.expect("the row settled");
    assert_eq!(end, TransferEnd::Done);

    assert_eq!(env.settled("nope").await, TransferEnd::Removed);
    assert_eq!(env.settled("12345").await, TransferEnd::Removed);
    for (name, direct, want) in [("promised", true, TransferEnd::Done), ("regular", false, TransferEnd::Removed)] {
        let id = if direct {
            env.download_to("b.txt", "/l/dropped/b.txt").await.unwrap()
        } else {
            env.download(HOME, &["b.txt"], "/l/dropped").await.unwrap();
            row(&env, 0).id
        };
        env.finish(links(&env).last().unwrap(), Ok(())).await;
        env.transfers.clear_finished();
        assert!(env.transfers.state().rows.is_empty(), "{name}");
        assert_eq!(env.settled(&id).await, want, "{name}");
        assert_eq!(env.settled(&id).await, TransferEnd::Removed, "{name}");
    }

    let id = env.download_to("b.txt", "/l/1/b.txt").await.unwrap();
    env.finish(links(&env).last().unwrap(), refused_file()).await;
    let status = find(&env, &id).status;
    assert!(!status.is_empty());
    assert_eq!(env.settled(&id).await, TransferEnd::Failed { reason: status });

    let id = env.download_to("b.txt", "/l/2/b.txt").await.unwrap();
    env.finish(links(&env).last().unwrap(), Err(FileError::Exists)).await;
    assert_eq!(env.settled(&id).await, TransferEnd::Skipped);

    let id = env.download_to("b.txt", "/l/3/b.txt").await.unwrap();
    let mut waiting = pin!(env.transfers.settled(id.clone()));
    assert!(pending(waiting.as_mut()).await);
    env.transfers.remove(id);
    let end = tokio::time::timeout(Duration::from_secs(10), waiting).await.expect("the row settled");
    assert_eq!(end, TransferEnd::Removed);

    let id = env.download_to("b.txt", "/l/4/b.txt").await.unwrap();
    env.transfers.pause(id.clone());
    env.settle().await;
    assert_eq!(find(&env, &id).state, TransferState::Paused);
    let scope = |scope| {
        env.transfers.set_filter(TransferFilter { scope, ..Default::default() });
        page(&env.transfers.state())
    };
    assert!(!scope(TransferScope::Queued).contains(&id));
    assert!(scope(TransferScope::Paused).contains(&id));
    scope(TransferScope::All);
    let early = tokio::time::timeout(Duration::from_millis(200), env.transfers.settled(id.clone())).await;
    assert!(early.is_err(), "{early:?}");
    env.transfers.resume(id.clone());
    env.settle().await;
    finish(links(&env).last().unwrap(), Ok(()));
    assert_eq!(env.settled(&id).await, TransferEnd::Done);
}

async fn sent(task: JoinHandle<Result<String, AppError>>) -> Result<String, AppError> {
    tokio::time::timeout(Duration::from_secs(10), task).await.expect("the send returned").unwrap()
}

async fn pending(mut future: std::pin::Pin<&mut impl Future>) -> bool {
    poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx))).await.is_pending()
}

async fn with_tmp() -> Env {
    let env = env().await;
    env.mock.remote(env.connection).put_dir("/tmp");
    env
}

fn private_dirs(env: &Env) -> Vec<String> {
    let calls = env.mock.calls().into_iter();
    calls
        .filter_map(|call| call.strip_prefix(&format!("{} ", method::FILES_MAKE_PRIVATE_DIR)).map(str::to_owned))
        .collect()
}

fn in_private_dir(path: &str, under: &str) -> bool {
    let dir = super::parent(path).unwrap_or_default();
    let hex = dir.strip_prefix(under).unwrap_or_default();
    hex.len() == 16 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn sent_to(env: &Env, paths: &[&str]) -> Vec<String> {
    let rows = env.transfers.state().rows;
    let sent = |path: &&str| {
        rows.iter()
            .find(|row| env.transfers.local_path(row.id.clone()) == *path)
            .map(|row| row.id.clone())
    };
    paths
        .iter()
        .map(|path| env.transfers.remote_path(sent(path).expect("a row for every path")))
        .collect()
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap()
}

fn named_row(env: &Env, name: &str) -> TransferRow {
    env.transfers.state().rows.into_iter().find(|row| row.name == name).unwrap()
}

#[test]
fn typed_paths_escape_or_refuse() {
    let typed = |paths: &[&str]| typed_paths(paths.iter().map(|path| (*path).to_owned()).collect());
    assert_eq!(typed(&["/a b/c'd$(x);e!*.txt"]).unwrap(), "/a\\ b/c\\'d\\$\\(x\\)\\;e\\!\\*.txt ");
    assert_eq!(typed(&["/tmp/图 1.png"]).unwrap(), "/tmp/图\\ 1.png ");
    assert_eq!(typed(&["/a\\b"]).unwrap(), "/a\\\\b ");
    assert_eq!(typed(&["/a+b:c@d%e,f=g_h-i.j", "/x y"]).unwrap(), "/a+b:c@d%e,f=g_h-i.j /x\\ y ");
    for bad in ["a/b", "/a\nb", "/a\x1bb", ""] {
        assert_eq!(typed(&[bad]), failure("error-file-invalid"), "{bad:?}");
    }
    assert_eq!(typed(&[]).unwrap(), "");
}

async fn set_encoding(env: &Env, encoding: &str) {
    let p = env.mock.connection(env.connection).await.unwrap().unwrap();
    let draft = ConnectionDraft {
        name: p.name,
        host: p.host,
        port: p.port,
        user: p.user,
        auth: p.auth,
        jump: p.jump,
        proxy: p.proxy,
        known_hosts: p.known_hosts,
        group: p.group,
        notes: p.notes,
        incomplete: p.incomplete,
        tags: p.tags,
        favorite: p.favorite,
        options: ConnectionOptions {
            encoding: encoding.to_owned(),
            ..p.options
        },
    };
    let keep = || SecretChange::Keep;
    env.mock.save_connection(Some(p.id), draft, Some(p.edit_version), keep(), keep()).await.unwrap();
}

async fn opened_with(env: &Env, encoding: &str) -> String {
    set_encoding(env, encoding).await;
    let session = env.app.sessions().connect(env.connection.to_string());
    env.settle().await;
    session
}

#[tokio::test]
async fn sent_names_are_safe_unique_and_encodable() {
    let cases = [
        (
            "shell",
            None,
            &["/l/a b'$(x)\n;.txt", "/l/报告 终稿.pdf", "/l/..."][..],
            &["a_b___x___.txt", "报告_终稿.pdf", "file"][..],
        ),
        (
            "non-UTF-8",
            Some(ENCODINGS[1]),
            &["/l/报告 终稿.pdf", "/l/中.txt", "/l/文.txt"],
            &["_____.pdf", "_.txt", "_-2.txt"],
        ),
        (
            "collisions",
            None,
            &[
                "/l/a/x.png",
                "/l/b/X.PNG",
                "/l/c/x.png",
                "/l/a/archive.tar.gz",
                "/l/b/archive.tar.gz",
                "/l/a/notes",
                "/l/b/notes",
            ],
            &["x.png", "X-2.PNG", "x-3.png", "archive.tar.gz", "archive.tar-2.gz", "notes", "notes-2"],
        ),
    ];
    for (name, encoding, paths, want) in cases {
        let env = with_tmp().await;
        let session = match encoding {
            Some(enc) => opened_with(&env, enc).await,
            None => env.session.clone(),
        };
        for &path in paths {
            env.mock.set_local(path.into(), local(Kind::File));
        }
        let task = env.sending(&session, paths).await;
        let remotes = sent_to(&env, paths);
        let names: Vec<_> = remotes.iter().map(|remote| last(remote)).collect();
        assert_eq!(names, want, "{name}");
        for row in env.transfers.state().rows {
            assert_eq!(last(&env.transfers.remote_path(row.id.clone())), row.name, "{name}");
        }
        let mut finished = 0;
        while finished < paths.len() {
            let started = links(&env);
            assert!(started.len() > finished, "{name}: no transfer started");
            for link in &started[finished..] {
                finish(link, Ok(()));
            }
            finished = started.len();
            env.settle().await;
        }
        let text = sent(task).await.unwrap();
        assert_eq!(text, format!("{} ", remotes.join(" ")), "{name}");
        assert!(!text.contains(['\\', '\r', '\n']), "{name}: {text:?}");
    }
}

#[tokio::test]
async fn names_follow_the_encoding_the_shell_opened_with() {
    let env = with_tmp().await;
    env.mock.set_local("/l/中.txt".into(), local(Kind::File));
    let session = opened_with(&env, ENCODINGS[1]).await;
    let _task = env.sending(&env.session, &["/l/中.txt"]).await;
    assert_eq!(last(&links(&env)[0].request.remote), "中.txt");
    set_encoding(&env, ENCODINGS[0]).await;
    let _task = env.sending(&session, &["/l/中.txt"]).await;
    assert_eq!(last(&links(&env)[1].request.remote), "_.txt");
}

#[tokio::test]
async fn send_uploads_into_a_new_private_directory() {
    let env = with_tmp().await;
    let task = env.sending(&env.session, &["/l/a.bin"]).await;
    assert_eq!(private_dirs(&env).len(), 1);
    let remote = links(&env)[0].request.remote.clone();
    assert!(in_private_dir(&remote, "/tmp/rokan-") && remote.ends_with("/a.bin"), "{remote}");
    let files = env.mock.open_files(env.connection, false, None).await.unwrap();
    assert_eq!(files.lstat(super::parent(&remote).unwrap()).await.unwrap().mode, Some(0o700));
    assert_eq!(row(&env, 0).name, "a.bin");
    let _second = env.sending(&env.session, &["/l/a.bin"]).await;
    let other = links(&env)[1].request.remote.clone();
    assert_ne!(super::parent(&remote), super::parent(&other));
    assert!(other.ends_with("/a.bin"), "{other}");
    assert_eq!(private_dirs(&env).len(), 2);
    finish(&links(&env)[0], Ok(()));
    assert_eq!(sent(task).await.unwrap(), format!("{remote} "));
}

async fn recent(env: &Env) -> Vec<(bool, String)> {
    let recent = env.mock.recent_paths().await.unwrap().into_iter();
    recent
        .filter(|recent| recent.connection == env.connection)
        .map(|recent| (recent.folder, recent.path))
        .collect()
}

#[tokio::test]
async fn queued_transfers_record_recent_paths_but_sends_do_not() {
    let env = env().await;
    env.app.hosts().reload().await.unwrap();
    env.upload(&["/l/a.bin"], None).await.unwrap();
    env.download(HOME, &["sub", "b.txt"], "/dl").await.unwrap();
    env.download_to("lf", "/dl/lf").await.unwrap();
    let used = [
        (false, "/home/mock/lf"),
        (false, "/home/mock/b.txt"),
        (true, "/home/mock/sub"),
        (false, "/home/mock/a.bin"),
    ];
    assert_eq!(recent(&env).await, used.map(|(folder, path)| (folder, path.to_owned())));
    env.mock.remote(env.connection).put_dir("/tmp");
    let _task = env.sending(&env.session, &["/l/1.bin"]).await;
    assert_eq!(recent(&env).await.len(), used.len());
    let files = env.app.files();
    let id = files.search("a.bin".into())[0].id.clone();
    let missing = Err(app_error(&Text::new("error-file-not-found")));
    assert_eq!(files.reveal(env.session.clone(), id.clone()).await, missing);
    env.settle().await;
    assert_eq!(files.search("a.bin".into()).len(), 1);
    env.finish(&links(&env)[0], Ok(())).await;
    assert_eq!(files.reveal(env.session.clone(), id).await, missing);
    env.settle().await;
    assert!(files.search("a.bin".into()).is_empty());
}

#[tokio::test]
async fn send_falls_back_only_to_a_verified_private_directory() {
    for name in ["missing", "unverifiable", "public"] {
        let env = env().await;
        let remote = env.mock.remote(env.connection);
        if name != "missing" {
            remote.put_dir("/tmp");
        }
        if name == "public" {
            remote.ignore_modes();
            assert_eq!(env.send(&env.session, &["/l/a.bin"]).await, failure("transfer-send-no-dir"), "{name}");
            assert!(env.transfers.state().rows.is_empty() && links(&env).is_empty(), "{name}");
        } else {
            if name == "unverifiable" {
                env.mock.fail_next(method::FILES_LSTAT, BackendError::Unavailable);
            }
            let _task = env.sending(&env.session, &["/l/a.bin"]).await;
            let path = links(&env)[0].request.remote.clone();
            assert!(in_private_dir(&path, "/home/mock/.rokan-"), "{name}: {path}");
        }
        assert_eq!(private_dirs(&env).len(), 2, "{name}");
        assert!(private_dirs(&env)[0].starts_with("/tmp/rokan-"), "{name}");
    }
}

#[tokio::test]
async fn send_refuses_a_session_that_cannot_take_it() {
    let env = env().await;
    let opened = || env.calls_of(method::OPEN_FILES);
    let before = opened();
    let local = env.app.sessions().open_local();
    env.settle().await;
    let image = StagedImage::create().unwrap();
    let path = image.as_path().to_owned();
    std::fs::write(&path, b"fixture").unwrap();
    assert_eq!(env.transfers.send_image(local.clone(), 1, image).await, failure("files-no-session"));
    assert!(!path.parent().unwrap().exists());
    assert_eq!(env.send(&local, &["/l/a.bin"]).await, failure("files-no-session"));
    assert_eq!(env.send("nope", &["/l/a.bin"]).await, failure("files-no-session"));
    assert_eq!(env.send(&Uuid::nil().to_string(), &["/l/a.bin"]).await, failure("files-no-session"));
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
    env.settle().await;
    assert_eq!(env.send(&env.session, &["/l/a.bin"]).await, failure("transfer-send-disconnected"));
    assert!(env.transfers.state().rows.is_empty());
    assert_eq!((opened(), private_dirs(&env).len()), (before, 0));
}

#[tokio::test]
async fn send_refuses_once_its_session_reconnected() {
    let env = with_tmp().await;
    let paths = vec!["/l/a.bin".to_owned()];
    let stale = tokio::time::timeout(Duration::from_secs(10), env.transfers.send(env.session.clone(), 2, paths.clone())).await;
    assert_eq!(stale.ok(), Some(failure("transfer-send-disconnected")));
    let opened = env.calls_of(method::OPEN_FILES);
    let gate = env.mock.gate_after(method::OPEN_FILES, opened + 1);
    let (transfers, session) = (env.transfers.clone(), env.session.clone());
    let task = tokio::spawn(async move { transfers.send(session, 1, paths).await });
    gate.entered().await;
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
    env.mock.emit_session(0, SessionEvent::Reconnected);
    let again = |_: &Recorder| env.app.files().remote(&env.session).is_some_and(|remote| remote.connected && remote.epoch == 2);
    tokio::time::timeout(Duration::from_secs(10), env.rec.until(again))
        .await
        .expect("the session reconnected");
    gate.release();
    let sent = tokio::time::timeout(Duration::from_secs(10), task).await.expect("the send returned");
    assert_eq!(sent.unwrap(), failure("transfer-send-disconnected"));
    assert!(env.transfers.state().rows.is_empty() && links(&env).is_empty());
    assert!(private_dirs(&env).is_empty());
}

#[tokio::test]
async fn send_goes_only_to_the_route_its_shell_opened_on() {
    let env = env().await;
    let remote = env.mock.remote(env.connection);
    remote.put_dir("/tmp");
    let other = env.app.sessions().connect(env.connection.to_string());
    env.settle().await;
    let task = env.sending(&other, &["/l/a.bin"]).await;
    assert_eq!(links(&env)[0].request.route, Some(Route(vec![(env.connection, 0)])));
    assert_eq!(env.app.files().state(other.clone()).status, crate::files::FilesStatus::None);
    remote.set_route(1);
    env.mock.fail_next(method::OPEN_FILES, BackendError::Unavailable);
    let opened = || env.calls_of(method::OPEN_FILES);
    let before = opened();
    assert_eq!(env.send(&other, &["/l/a.bin"]).await, failure("transfer-send-route-changed"));
    assert_eq!(opened(), before);
    assert_eq!((env.transfers.state().rows.len(), links(&env).len(), private_dirs(&env).len()), (1, 1, 1));
    let app = env.app.clone();
    tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
    assert!(sent(task).await.is_err());
}

#[tokio::test]
async fn invalid_batches_are_refused_before_enqueueing() {
    let env = with_tmp().await;
    env.mock.set_local(
        "/l/ln".into(),
        LocalEntry {
            link: true,
            ..local(Kind::Dir)
        },
    );
    assert_eq!(env.send(&env.session, &[]).await, failure("error-file-invalid"));
    for (name, error) in [("l/a.bin", "error-file-invalid"), ("/l/missing", "error-file-local-not-found")] {
        let paths = ["/l/a.bin", name];
        assert_eq!(env.send(&env.session, &paths).await, failure(error), "send {name}");
        assert_eq!(env.upload(&paths, None).await, failure(error), "upload {name}");
    }
    assert_eq!(env.send(&env.session, &["/l/a.bin", "/l/ln"]).await, named("transfer-folder-link", "ln"));
    assert!(private_dirs(&env).is_empty());
    env.mock.fail_next(method::OPEN_FILES, BackendError::Unavailable);
    assert_eq!(env.send(&env.session, &["/l/a.bin"]).await, Err(failed(&BackendError::Unavailable)));
    assert!(env.transfers.state().rows.is_empty() && links(&env).is_empty());
    assert!(private_dirs(&env).is_empty());
}

#[tokio::test]
async fn send_ends_with_the_first_row_that_does_not_finish() {
    let env = with_tmp().await;
    env.set_parallel(1).await;
    let task = env.sending(&env.session, &FIVE[..2]).await;
    env.transfers.pause(named_row(&env, "1.bin").id);
    env.settle().await;
    assert_eq!(links(&env).len(), 2);
    finish(&links(&env)[1], refused_file());
    let ended = sent(task).await;
    let (first, second) = (named_row(&env, "1.bin"), named_row(&env, "2.bin"));
    assert_eq!((first.state, second.state), (TransferState::Paused, TransferState::Failed));
    assert_eq!(ended, Err(AppError::Failed { message: second.status }));

    let env = with_tmp().await;
    let task = env.sending(&env.session, &FIVE[..2]).await;
    env.transfers.remove(named_row(&env, "2.bin").id);
    assert_eq!(sent(task).await, failure("transfer-send-stopped"));
}

#[tokio::test]
async fn send_remembers_finished_rows_cleared_before_polling() {
    for (name, batch_size) in [("together", 2), ("one at a time", 1)] {
        let env = with_tmp().await;
        let paths = FIVE[..2].iter().map(|path| (*path).to_owned()).collect();
        let mut sending = pin!(env.transfers.send(env.session.clone(), 1, paths));
        assert!(pending(sending.as_mut()).await, "{name}");
        env.settle().await;
        let remotes = sent_to(&env, &FIVE[..2]);
        for batch in links(&env).chunks(batch_size) {
            if batch_size == 1 {
                assert!(pending(sending.as_mut()).await, "{name}");
            }
            for link in batch {
                finish(link, Ok(()));
            }
            env.settle().await;
            env.transfers.clear_finished();
        }
        assert!(env.transfers.state().rows.is_empty(), "{name}");
        let text = tokio::time::timeout(Duration::from_secs(10), sending).await.expect("the send returned");
        assert_eq!(text, Ok(format!("{} ", remotes.join(" "))), "{name}");
    }
}

fn find(env: &Env, id: &str) -> TransferRow {
    env.transfers.state().rows.into_iter().find(|row| row.id == id).unwrap()
}

fn ids(state: &TransfersSnapshot) -> Vec<String> {
    state.rows.iter().map(|row| row.id.clone()).collect()
}

fn render(text: Text) -> String {
    text.render(&i18n::current())
}

fn shown_ids(state: &TransfersSnapshot, view: &TransferView) -> Vec<String> {
    view.shown.iter().map(|&i| state.rows[i as usize].id.clone()).collect()
}

fn page(state: &TransfersSnapshot) -> Vec<String> {
    shown_ids(state, &state.page)
}

#[tokio::test(start_paused = true)]
async fn upload_paths_progress_and_completion() {
    let (env, link) = uploading().await;
    let request = &link.request;
    assert_eq!(
        (request.direction, request.local.as_path(), request.remote.as_str()),
        (Direction::Upload, Path::new("/l/a.bin"), "/home/mock/a.bin")
    );
    assert_eq!((request.connection, request.overwrite, link.interactive), (env.connection, false, true));
    let first = row(&env, 0);
    assert_eq!(
        (first.name.as_str(), first.folder, first.direction, first.state),
        ("a.bin", false, TransferDirection::Upload, TransferState::Running)
    );
    assert!(first.from.ends_with("/l/"));
    assert_eq!(
        (first.to.as_str(), first.host, first.connection),
        ("/home/mock/", env.mock.connections().await.unwrap()[0].name.clone(), env.connection.to_string())
    );
    link.emit(started(1000, 0, None));
    link.set_progress(500, 1000);
    tick(&env.app).await;
    let running = row(&env, 0);
    assert_eq!((running.percent, running.moved, running.total), (Some(50), 500, Some(1000)));
    assert_eq!(running.size, format::bytes(1000));
    assert!(running.started.is_some() && running.finished.is_none());

    assert!(!running.rates.is_empty());
    env.finish(&link, Ok(())).await;
    let done = row(&env, 0);
    assert_eq!((done.state, done.rates.len(), done.rate), (TransferState::Done, 0, 0));
    let time = Timestamp::from_second(done.finished.unwrap())
        .unwrap()
        .to_zoned_datetime(zone::system())
        .strftime("%H:%M")
        .to_string();
    assert_eq!((done.percent, done.status, done.done_at, done.moved), (Some(100), time.clone(), time, 1000));
    assert_eq!(running.done_at, "");
    env.upload(&["/l/a.bin"], Some("sub")).await.unwrap();
    assert_eq!(links(&env)[1].request.remote, "/home/mock/sub/a.bin");
    assert_eq!(row(&env, 0).to, "/home/mock/sub/");
}

#[tokio::test(start_paused = true)]
async fn progress_text_without_a_total_or_a_speed() {
    let env = env().await;
    env.download(HOME, &["big.bin"], "/tmp/dl").await.unwrap();
    let listed = row(&env, 0);
    assert_eq!((listed.total, listed.percent, listed.size), (Some(1000), Some(0), format::bytes(1000)));

    let meta = Metadata {
        kind: Kind::File,
        size: None,
        modified: None,
        mode: None,
        ids: None,
    };
    let raw = Entry {
        name: "raw.bin".into(),
        addressable: true,
        meta,
        owner: None,
    };
    env.mock.remote(env.connection).put_raw(HOME, raw);
    env.app.files().refresh(env.session.clone()).await.unwrap();
    env.download(HOME, &["raw.bin"], "/tmp/dl").await.unwrap();
    let unknown = row(&env, 1);
    assert_eq!(
        (
            unknown.name.as_str(),
            unknown.total,
            unknown.percent,
            unknown.size.as_str(),
            unknown.eta.as_str()
        ),
        ("raw.bin", None, None, "", "")
    );
    let empty = links(&env)[1].clone();
    empty.emit(started(0, 0, None));
    env.settle().await;
    assert_eq!((find(&env, &unknown.id).total, find(&env, &unknown.id).percent), (Some(0), None));
    env.finish(&empty, Ok(())).await;
    assert_eq!(find(&env, &unknown.id).percent, Some(100));

    let over = links(&env)[0].clone();
    over.emit(started(1000, 0, None));
    over.set_progress(2000, 1000);
    env.upload(&["/l/a.bin"], None).await.unwrap();
    let huge = links(&env)[2].clone();
    huge.emit(started(u64::MAX / 2, 0, None));
    huge.set_progress(u64::MAX / 4, u64::MAX / 2);
    tick(&env.app).await;
    assert_eq!(find(&env, &listed.id).percent, Some(100));
    let upload = env.transfers.state().rows.into_iter().find(|row| row.name == "a.bin").unwrap();
    assert_eq!((upload.percent, upload.total), (Some(49), Some(u64::MAX / 2)));
}

#[tokio::test(start_paused = true)]
async fn speed_uses_the_last_five_seconds_and_eta_rounds_up() {
    let env = env().await;
    let steady = [4000; 5];
    let ramp = [1000, 2000, 3000, 4000, 5000, 6000];
    for (total, deltas, secs) in [
        (100_000, &ramp[..], 20),
        (22_000, &steady, 1),
        (256_001, &steady, 60),
        (260_000, &steady, 60),
        (260_001, &steady, 61),
        (14_180_001, &steady, 3541),
        (14_420_000, &steady, 3600),
        (14_420_001, &steady, 3601),
    ] {
        env.upload(&["/l/a.bin"], None).await.unwrap();
        let link = links(&env).last().unwrap().clone();
        link.emit(started(total, 0, None));
        let mut moved = 0;
        for &delta in deltas {
            moved += delta;
            link.set_progress(moved, total);
            tick(&env.app).await;
        }
        let running = row(&env, 0);
        let eta = render(Text::new("transfer-eta").arg("time", Arg::Str(format::remaining_in(secs, &i18n::current()))));
        assert_eq!((running.rate, running.speed, running.eta), (4000, speed(4000), eta), "total {total}");
        let state = env.transfers.state();
        assert_eq!((state.upload_speed, state.download_speed.as_str()), (speed(4000), ""), "total {total}");
        if total == 100_000 {
            for _ in 0..60 {
                moved += 1000;
                link.set_progress(moved, total);
                tick(&env.app).await;
            }
            let history = row(&env, 0);
            let rates: Vec<_> = history.rates.into_iter().flatten().collect();
            assert_eq!(rates.len(), 60, "total {total}");
            assert_eq!(history.average, speed(rates.iter().sum::<u64>() / 60), "total {total}");
        }
        for _ in 0..5 {
            tick(&env.app).await;
        }
        let idle = row(&env, 0);
        assert_eq!((idle.rate, idle.speed.as_str(), idle.eta.as_str()), (0, "", ""), "total {total}");
        env.finish(&link, Ok(())).await;
        env.transfers.clear_finished();
    }
}

#[tokio::test(start_paused = true)]
async fn a_resume_offset_is_not_speed() {
    let (env, link) = uploading().await;
    link.emit(started(10_000, 4096, None));
    link.set_progress(4096, 10_000);
    tick(&env.app).await;
    assert_eq!((row(&env, 0).rate, row(&env, 0).moved), (0, 4096));

    link.emit(TransferEvent::Session(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)));
    tick(&env.app).await;
    let lost = row(&env, 0);
    assert_eq!((lost.state, lost.speed.as_str(), lost.average.as_str()), (TransferState::Reconnecting, "", ""));
    link.emit(TransferEvent::Session(SessionEvent::Reconnected));
    link.emit(started(10_000, 0, None));
    link.set_progress(100, 10_000);
    tick(&env.app).await;
    assert_eq!((row(&env, 0).rate, row(&env, 0).moved), (100, 100));

    let back = row(&env, 0);
    assert_eq!((back.speed, back.average, back.transferred), (speed(100), speed(100), format::bytes(100)));
    link.emit(TransferEvent::Verifying);
    env.settle().await;
    let verifying = env.transfers.state();
    let shown = (verifying.rows[0].rate, verifying.rows[0].speed.as_str(), verifying.rows[0].eta.as_str());
    assert_eq!((shown, verifying.upload_speed.as_str()), ((0, "", ""), ""));
}

#[tokio::test(start_paused = true)]
async fn an_ended_attempt_reports_its_final_progress() {
    let env = env().await;
    env.upload(&FIVE[..2], None).await.unwrap();
    let first = ids(&env.transfers.state());
    for link in links(&env) {
        link.emit(started(1000, 0, None));
        link.set_progress(300, 1000);
    }
    finish(&links(&env)[0], refused_file());
    env.transfers.pause(first[1].clone());
    env.settle().await;
    let status = Text::new("transfer-status-failed-part")
        .arg("reason", Arg::Str(text("error-file-permission")))
        .arg("size", Arg::Str(format::bytes(300)));
    assert_eq!(find(&env, &first[0]).status, render(status));
    let paused = find(&env, &first[1]);
    assert_eq!((paused.state, paused.percent), (TransferState::Paused, Some(30)));
}

#[tokio::test(start_paused = true)]
async fn summary_counts_running_rows_and_totals_include_the_queue() {
    let env = env().await;
    env.set_parallel(1).await;
    let queued = LocalEntry {
        size: 2000,
        ..local(Kind::File)
    };
    env.mock.set_local("/l/d.bin".into(), queued);
    env.upload(&["/l/1.bin"], None).await.unwrap();
    env.finish(&links(&env)[0], refused_file()).await;
    env.upload(&["/l/2.bin"], None).await.unwrap();
    env.finish(&links(&env)[1], Ok(())).await;
    env.upload(&["/l/3.bin", "/l/d.bin"], None).await.unwrap();
    let link = links(&env)[2].clone();
    link.emit(started(1000, 0, None));
    link.set_progress(400, 1000);
    tick(&env.app).await;
    let state = env.transfers.state();
    assert!(state.remaining.starts_with(&format::bytes(2600)), "{state:?}");
    assert_eq!(state.percent, Some(13));
    let header = env.transfers.header();
    assert_eq!(header.overview_summary, format!("In progress 1 · Overall progress 13% · {}", speed(400)));
    assert_eq!(header.status_text, format!("Downloads 0 · Uploads 1 · {}", speed(400)));
    assert_eq!(header.running_text, format!("Upload · {} · {}", speed(400), state.rows[0].eta));
    assert_eq!(header.first_running.as_ref(), Some(&state.rows[0]));
    env.transfers.select(Some(state.rows[0].id.clone()));
    assert_eq!(env.transfers.header().peers, state.rows[1..4]);
    let count = render(Text::new("transfer-summary-count").arg("n", Arg::Num(1)));
    assert_eq!(state.summary, format!("{count} · 40% · {}", speed(400)));

    env.set_parallel(2).await;
    let second = links(&env)[3].clone();
    second.emit(started(2000, 0, None));
    second.set_progress(500, 2000);
    tick(&env.app).await;
    let count = render(Text::new("transfer-summary-count").arg("n", Arg::Num(2)));
    let state = env.transfers.state();
    assert_eq!(state.summary, format!("{count} · 30% · {}", state.upload_speed));
    env.finish(&link, Ok(())).await;
    env.finish(&second, Ok(())).await;
    let state = env.transfers.state();
    assert_eq!((state.remaining.as_str(), state.percent, state.summary.as_str()), ("", None, ""));
}

#[tokio::test(start_paused = true)]
async fn prioritize_and_clear() {
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..3], None).await.unwrap();
    let first = ids(&env.transfers.state());
    let queued = |n: i64| render(Text::new("transfer-status-queued").arg("n", Arg::Num(n)));
    let place = |id: &str| find(&env, id).status;
    assert_eq!(place(&first[1]), queued(1));
    assert_eq!(place(&first[2]), queued(2));
    assert_eq!(place(&first[0]), String::new());

    let revision = env.transfers.state().revision;
    env.transfers.prioritize(first[2].clone());
    let state = env.transfers.state();
    assert_eq!(ids(&state), [first[0].clone(), first[2].clone(), first[1].clone()]);
    assert!(state.revision > revision);
    assert_eq!(place(&first[2]), queued(1));
    assert_eq!(place(&first[1]), queued(2));

    env.finish(&links(&env)[0], Ok(())).await;
    assert_eq!(links(&env)[1].request.remote, "/home/mock/3.bin");
    assert_eq!(place(&first[1]), queued(1));
    env.transfers.clear_finished();
    assert_eq!(ids(&env.transfers.state()), [first[2].clone(), first[1].clone()]);
}

#[tokio::test(start_paused = true)]
async fn the_filter_sections_and_hosts() {
    let env = env().await;
    let other = env.mock.connections().await.unwrap()[1].clone();
    let session = env.app.sessions().connect(other.id.to_string());
    env.settle().await;
    env.app.files().open(session.clone()).await.unwrap();
    let upload_other = |path: &'static str| {
        let transfers = env.transfers.clone();
        let session = session.clone();
        let visit = env.app.files().state(session.clone()).visit;
        async move { transfers.upload(session, HOME.into(), visit, vec![path.into()], None).await }
    };
    env.set_parallel(1).await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    env.finish(&links(&env)[0], Ok(())).await;
    env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap();
    env.finish(&links(&env)[1], Ok(())).await;
    upload_other("/l/1.bin").await.unwrap();
    env.settle().await;
    env.finish(&links(&env)[2], refused_file()).await;
    upload_other("/l/2.bin").await.unwrap();
    env.upload(&["/l/3.bin"], None).await.unwrap();

    let id = |name: &str| named_row(&env, name).id;
    let (uploaded, downloaded, failed, running, queued) = (id("a.bin"), id("b.txt"), id("1.bin"), id("2.bin"), id("3.bin"));
    let all = env.transfers.state();
    let order = [&running, &queued, &failed, &downloaded, &uploaded].map(|id| id.clone());
    assert_eq!(ids(&all), order);
    let sections: Vec<(TransferGroup, String, u32)> = all.page.sections.iter().map(|s| (s.group, s.title.clone(), s.count)).collect();
    assert_eq!(
        sections,
        [
            (TransferGroup::Running, text("transfer-section-running"), 1),
            (TransferGroup::Queued, text("transfer-section-queued"), 1),
            (TransferGroup::Failed, text("transfer-section-failed"), 1),
            (TransferGroup::Done, text("transfer-section-done"), 2),
        ]
    );
    let counts = |s: &TransfersSnapshot| (s.total, s.running, s.queued, s.failed, s.done, s.uploads, s.downloads, s.unfinished);
    assert_eq!(counts(&all), (5, 1, 1, 1, 2, 4, 1, 2));
    let mine = env.mock.connections().await.unwrap()[0].clone();
    let hosts: Vec<_> = all.hosts.iter().map(|host| (host.connection.clone(), host.name.clone(), host.count)).collect();
    assert_eq!(hosts, [(other.id.to_string(), other.name, 2), (mine.id.to_string(), mine.name, 3)]);

    let filtered = |scope, direction, connection: Option<&Uuid>| {
        env.transfers.set_filter(TransferFilter {
            query: String::new(),
            scope,
            direction,
            connection: connection.map(Uuid::to_string),
        });
        let state = env.transfers.state();
        assert_eq!((counts(&state), &state.hosts), (counts(&all), &all.hosts));
        state
    };
    assert_eq!(page(&filtered(TransferScope::Running, None, None)), std::slice::from_ref(&running));
    assert_eq!(page(&filtered(TransferScope::Queued, None, None)), std::slice::from_ref(&queued));
    assert_eq!(page(&filtered(TransferScope::Failed, None, None)), std::slice::from_ref(&failed));
    let done = filtered(TransferScope::Done, None, None);
    assert_eq!(page(&done), [downloaded.clone(), uploaded.clone()]);
    assert_eq!(ids(&done), order);
    assert_eq!(
        done.page.sections.iter().map(|s| (s.group, s.count)).collect::<Vec<_>>(),
        [(TransferGroup::Done, 2)]
    );
    let downloads = filtered(TransferScope::All, Some(TransferDirection::Download), None);
    assert_eq!(page(&downloads), std::slice::from_ref(&downloaded));
    let uploads = filtered(TransferScope::All, Some(TransferDirection::Upload), None);
    assert_eq!(page(&uploads), [&running, &queued, &failed, &uploaded].map(|id| id.clone()));
    let theirs = filtered(TransferScope::All, None, Some(&other.id));
    assert_eq!(page(&theirs), [running.clone(), failed.clone()]);
    assert_eq!(theirs.filter.connection, Some(other.id.to_string()));
    assert_eq!(theirs.page.sections.iter().map(|s| s.count).sum::<u32>(), 2);
    assert_eq!(shown_ids(&theirs, &theirs.panel), order);
    assert_eq!(theirs.panel.sections.iter().map(|s| s.count).sum::<u32>(), 5);
    env.transfers.set_filter(TransferFilter {
        query: "B.TXT".into(),
        ..Default::default()
    });
    assert_eq!(page(&env.transfers.state()), std::slice::from_ref(&downloaded));

    use TransferAction::{CopyRemotePath, Pause, Prioritize, Remove, Retry, Reveal};
    let shown = |id: &str| (find(&env, id).primary, find(&env, id).actions);
    assert_eq!(shown(&downloaded), (Some(Reveal), vec![Reveal, Remove, CopyRemotePath]));
    assert_eq!(shown(&failed), (Some(Retry), vec![Retry, Remove, CopyRemotePath]));
    assert_eq!(shown(&queued), (Some(Pause), vec![Pause, Prioritize, Remove, CopyRemotePath]));
    assert_eq!(shown(&running), (Some(Pause), vec![Pause, Remove, CopyRemotePath]));
    assert_eq!(shown(&uploaded), (None, vec![Remove, CopyRemotePath]));
    let paths = |id: &str| (env.transfers.local_path(id.into()), env.transfers.remote_path(id.into()));
    assert_eq!(paths(&downloaded), ("/tmp/dl/b.txt".into(), "/home/mock/b.txt".into()));
    assert_eq!(paths(&uploaded), ("/l/a.bin".into(), "/home/mock/a.bin".into()));
    assert_eq!(paths("nope"), (String::new(), String::new()));

    env.transfers.remove(running);
    env.transfers.remove(failed);
    let state = env.transfers.state();
    assert_eq!((state.filter.connection, state.rows.len(), state.total), (None, 3, 3));
}

fn names(state: &TransfersSnapshot, view: &TransferView) -> Vec<String> {
    view.shown.iter().map(|&i| state.rows[i as usize].name.clone()).collect()
}

fn sort(column: &str, ascending: bool) -> Option<SortState> {
    Some(SortState {
        column: column.into(),
        ascending,
    })
}

async fn five_named(env: &Env) {
    let sized = [
        ("Zeta.bin", 100),
        ("beta.bin", 500),
        ("delta.bin", 300),
        ("Alpha.bin", 200),
        ("charlie.bin", 400),
    ];
    for (name, size) in sized {
        env.mock.set_local(format!("/l/{name}").into(), LocalEntry { size, ..local(Kind::File) });
    }
    env.set_parallel(2).await;
    let paths: Vec<String> = sized.iter().map(|(name, _)| format!("/l/{name}")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    env.upload(&paths, None).await.unwrap();
}

#[tokio::test]
async fn sorting_is_local_to_the_selected_list_and_section() {
    use TransferList::{Page, Panel};
    let queue = ["Zeta.bin", "beta.bin", "delta.bin", "Alpha.bin", "charlie.bin"];
    let env = env().await;
    let columns = env.transfers.state().columns;
    let sortable: Vec<_> = columns.iter().filter(|c| c.sortable).map(|c| c.id.as_str()).collect();
    assert_eq!(sortable, ["name", "host", "from", "to", "size", "progress", "speed"]);
    for (id, key) in [("direction", "transfers-column-direction"), ("actions", "transfers-column-actions")] {
        let column = columns.iter().find(|c| c.id == id).unwrap();
        assert_eq!(column.title, text(key), "{id}");
    }
    for id in ["actions", "direction", "bogus"] {
        let refused = env.transfers.set_sort(Page, Some(id.into()), true).await;
        assert_eq!(refused, failure("hosts-column-not-sortable"), "{id}");
    }
    five_named(&env).await;
    let before = env.transfers.state();
    assert_eq!(names(&before, &before.page), queue);
    for (list, column, ascending, want) in [
        (Page, "name", true, ["beta.bin", "Zeta.bin", "Alpha.bin", "charlie.bin", "delta.bin"]),
        (Panel, "size", false, ["beta.bin", "Zeta.bin", "charlie.bin", "delta.bin", "Alpha.bin"]),
    ] {
        let version = env.transfers.header().version;
        env.transfers.set_sort(list, Some(column.into()), ascending).await.unwrap();
        let header = env.transfers.header();
        let page = env.transfers.rows(list, 0, header.total);
        assert_ne!(header.version, version);
        assert_eq!(page.version, header.version);
        assert_eq!(page.rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), want);
        let state = env.transfers.state();
        let (sorted, other) = match list {
            Page => (&state.page, &state.panel),
            Panel => (&state.panel, &state.page),
        };
        assert_eq!(names(&state, sorted), want, "{list:?}");
        assert_eq!(names(&state, other), queue, "{list:?}");
        assert_eq!((&sorted.sort, &other.sort), (&sort(column, ascending), &None), "{list:?}");
        let sections: Vec<(TransferGroup, u32)> = sorted.sections.iter().map(|s| (s.group, s.count)).collect();
        assert_eq!(sections, [(TransferGroup::Running, 2), (TransferGroup::Queued, 3)], "{list:?}");
        assert_eq!(ids(&state), ids(&before), "{list:?}");
        if list == Page {
            env.transfers.set_sort(Page, Some("name".into()), false).await.unwrap();
            env.transfers.set_sort(Page, None, true).await.unwrap();
            let cleared = env.transfers.state();
            assert_eq!(names(&cleared, &cleared.page), queue, "{list:?}");
            assert_eq!(cleared.page.sort, None, "{list:?}");
            assert_eq!(env.app.settings().table("transfers".into()).unwrap().sort, None, "{list:?}");
        }
    }
    env.transfers.set_sort(Page, Some("name".into()), true).await.unwrap();
    let (app, _rec) = crate::testing::start(env.mock.clone(), "en-US").await;
    let restored = app.transfers().state();
    assert_eq!((restored.page.sort, restored.panel.sort), (sort("name", true), sort("size", false)));
}

#[tokio::test]
async fn pause_and_resume_all_cover_running_and_queued_rows() {
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..3], None).await.unwrap();
    assert_eq!(env.transfers.state().pausable, 3);
    links(&env)[0].emit(started(1000, 0, None));
    env.transfers.pause_all();
    env.settle().await;
    let state = env.transfers.state();
    assert_eq!((state.paused, state.pausable), (3, 0));
    assert_eq!(links(&env)[0].stops(), [true]);
    assert!(env.mock.discards().is_empty());
    env.transfers.resume_all();
    env.settle().await;
    let state = env.transfers.state();
    assert_eq!((state.paused, state.running, state.queued), (0, 1, 2));
}

#[tokio::test]
async fn a_conflict_says_whether_its_row_has_other_files() {
    let env = env().await;
    env.set_parallel(1).await;
    let remote = env.mock.remote(env.connection);
    for name in ["1", "2", "3"] {
        remote.put_file(&format!("/home/mock/c/{name}"), 10, TIME, 0o644);
    }
    env.app.files().refresh(env.session.clone()).await.unwrap();
    env.download(HOME, &["c"], "/tmp/dl").await.unwrap();
    let first = conflict_of(&env, 0).await;
    assert_eq!((first.more, first.others), (0, true));
    env.transfers.resolve(first.id, ConflictChoice::Skip, false).unwrap();
    env.settle().await;
    env.finish(&links(&env)[1], Ok(())).await;
    let last = conflict_of(&env, 2).await;
    assert_eq!((last.more, last.others), (0, false));
    env.transfers.resolve(last.id, ConflictChoice::Skip, false).unwrap();
    env.settle().await;

    env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap();
    let single = conflict_of(&env, 3).await;
    assert_eq!((single.more, single.others), (0, false));
}

#[tokio::test(start_paused = true)]
async fn pause_preserves_progress_and_resume_continues_from_the_part() {
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..2], None).await.unwrap();
    let first = ids(&env.transfers.state());
    let link = links(&env)[0].clone();
    link.emit(started(1000, 0, None));
    link.set_progress(400, 1000);
    tick(&env.app).await;
    env.transfers.pause(first[0].clone());
    env.settle().await;
    let paused = find(&env, &first[0]);
    assert_eq!(paused.actions, [TransferAction::Resume, TransferAction::Remove, TransferAction::CopyRemotePath]);
    assert_eq!(
        (paused.state, paused.percent, paused.status),
        (TransferState::Paused, Some(40), text("transfer-status-paused"))
    );
    assert_eq!((links(&env)[0].stops(), env.transfers.state().paused), (vec![true], 1));
    assert_eq!((links(&env).len(), find(&env, &first[1]).state), (2, TransferState::Running));

    env.finish(&links(&env)[1], Ok(())).await;
    env.transfers.resume(first[0].clone());
    env.settle().await;
    assert_eq!(links(&env).len(), 3);
    let (old, new) = (links(&env)[0].request.clone(), links(&env)[2].request.clone());
    assert_eq!((&new.local, &new.remote), (&old.local, &old.remote));
    assert_ne!(new.id, old.id);
    links(&env)[2].emit(started(1000, 400, None));
    env.settle().await;
    let resumed = render(Text::new("transfer-note-resumed").arg("size", Arg::Str(format::bytes(400))));
    let row = find(&env, &first[0]);
    assert_eq!((row.state, row.note), (TransferState::Running, resumed));
}

#[tokio::test]
async fn a_stopping_transfer_still_holds_its_slot() {
    use TransferState::{Paused, Queued, Running};
    for (name, remove) in [("remove", true), ("pause", false)] {
        let env = env().await;
        env.set_parallel(1).await;
        env.upload(&FIVE[..2], None).await.unwrap();
        let first = ids(&env.transfers.state());
        let gate = env.mock.gate(method::STOP_TRANSFER, 1);
        if remove {
            env.transfers.remove(first[0].clone());
        } else {
            env.transfers.pause(first[0].clone());
        }
        gate.entered().await;
        env.transfers.set_parallel(1).await.unwrap();
        assert_eq!(links(&env).len(), 1, "{name}");
        if remove {
            assert_eq!(env.states(), [Queued], "{name}");
        } else {
            assert_eq!(find(&env, &first[0]).state, Paused, "{name}");
            assert_eq!(find(&env, &first[1]).state, Queued, "{name}");
        }
        gate.release();
        env.settle().await;
        assert_eq!((find(&env, &first[1]).state, links(&env).len()), (Running, 2), "{name}");
        if remove {
            assert_eq!(env.states(), [Running], "{name}");
        }
    }
}

#[tokio::test]
async fn pause_then_resume_keeps_the_order() {
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..3], None).await.unwrap();
    let first = ids(&env.transfers.state());
    env.transfers.pause(first[1].clone());
    env.settle().await;
    let paused = env.transfers.state();
    assert_eq!(ids(&paused), [&first[0], &first[2], &first[1]].map(Clone::clone));
    assert_eq!(paused.page.sections.last().unwrap().group, TransferGroup::Paused);
    env.finish(&links(&env)[0], Ok(())).await;
    assert_eq!(links(&env)[1].request.remote, "/home/mock/3.bin");
    env.transfers.resume(first[1].clone());
    env.settle().await;
    let resumed = find(&env, &first[1]);
    let queued = render(Text::new("transfer-status-queued").arg("n", Arg::Num(1)));
    assert_eq!((links(&env).len(), resumed.state, resumed.status), (2, TransferState::Queued, queued));
    env.finish(&links(&env)[1], Ok(())).await;
    assert_eq!(links(&env)[2].request.remote, "/home/mock/2.bin");
}

#[tokio::test]
async fn a_pause_only_wins_before_the_attempt_finishes() {
    use TransferState::{Done, Failed, Paused};
    for (name, event, want, paused) in [
        ("published", TransferEvent::Finished(Ok(())), Done, 0),
        ("verifying", TransferEvent::Verifying, Paused, 1),
        ("failed", TransferEvent::Finished(Err(FileError::Unconfirmed)), Failed, 0),
    ] {
        let env = env().await;
        env.upload(&["/l/a.bin"], None).await.unwrap();
        let gate = env.mock.gate(method::STOP_TRANSFER, 1);
        env.transfers.pause(row(&env, 0).id);
        gate.entered().await;
        links(&env)[0].emit(event);
        gate.release();
        env.settle().await;
        let state = env.transfers.state();
        let row = &state.rows[0];
        assert_eq!((row.state, state.paused), (want, paused), "{name}");
        if want == Failed {
            assert_eq!(row.status, text("error-file-unconfirmed"), "{name}");
        }
    }
}

#[tokio::test]
async fn removing_a_paused_row_discards_its_part() {
    let env = env().await;
    env.set_parallel(2).await;
    env.upload(&FIVE[..3], None).await.unwrap();
    let first = ids(&env.transfers.state());
    let link = |i: usize| links(&env)[i].clone();
    link(0).emit(started(1000, 0, None));
    env.transfers.pause(first[0].clone());
    env.transfers.pause(first[2].clone());
    env.settle().await;
    env.transfers.remove(first[0].clone());
    env.settle().await;
    assert_eq!(env.mock.discards(), [link(0).request.clone()]);
    env.transfers.remove(first[2].clone());
    env.settle().await;
    assert_eq!(env.mock.discards().len(), 1);

    link(1).emit(started(1000, 0, None));
    let gate = env.mock.gate(method::STOP_TRANSFER, env.calls_of(method::STOP_TRANSFER) + 1);
    env.transfers.pause(first[1].clone());
    gate.entered().await;
    env.transfers.remove(first[1].clone());
    gate.release();
    env.settle().await;
    assert_eq!(link(1).stops(), [true]);
    assert_eq!(env.mock.discards(), [link(0).request.clone(), link(1).request.clone()]);
}

async fn conflict_of(env: &Env, link: usize) -> TransferConflict {
    asked(env, &links(env)[link]).await
}

pub(super) async fn asked(env: &Env, link: &MockTransfer) -> TransferConflict {
    env.finish(link, Err(FileError::Exists)).await;
    let conflicts = env.transfers.state().conflicts;
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    conflicts[0].clone()
}

fn skipped() -> String {
    render(Text::new("transfer-note-skipped").arg("n", Arg::Num(1)))
}

#[tokio::test]
async fn ask_leaves_the_target_alone_until_answered() {
    use TransferState::{Done, Running, Waiting};
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&FIVE[..2], None).await.unwrap();
    let first = ids(&env.transfers.state());
    assert!(!links(&env)[0].request.overwrite);
    let conflict = conflict_of(&env, 0).await;
    assert_eq!(
        (conflict.transfer.as_str(), conflict.name.as_str(), conflict.target.as_str(), conflict.more),
        (first[0].as_str(), "1.bin", "/home/mock/1.bin", 0)
    );
    let waiting = find(&env, &first[0]);
    assert_eq!((waiting.state, waiting.status), (Waiting, text("transfer-status-waiting")));
    assert!(env.mock.discards().is_empty());
    assert_eq!((links(&env).len(), links(&env)[1].request.remote.as_str()), (2, "/home/mock/2.bin"));
    assert_eq!(find(&env, &first[1]).state, Running);

    assert_eq!(env.transfers.state().queued, 1);
    assert_eq!(
        waiting.actions,
        [TransferAction::Resolve, TransferAction::Remove, TransferAction::CopyRemotePath]
    );
    env.transfers.pause(first[0].clone());
    env.settle().await;
    assert_eq!((find(&env, &first[0]).state, env.transfers.state().paused), (Waiting, 0));

    env.transfers.resolve(conflict.id, ConflictChoice::Overwrite, false).unwrap();
    env.settle().await;
    assert!(env.transfers.state().conflicts.is_empty());
    env.finish(&links(&env)[1], Ok(())).await;
    let again = links(&env)[2].clone();
    assert_eq!((again.request.remote.as_str(), again.request.overwrite), ("/home/mock/1.bin", true));
    env.finish(&again, Ok(())).await;
    assert_eq!(find(&env, &first[0]).state, Done);
    assert!(env.transfers.state().conflicts.is_empty());
}

#[tokio::test]
async fn skip_never_starts_an_overwrite() {
    let env = env().await;
    env.set_conflict(ConflictPolicy::Skip).await;
    let saved: serde_json::Value = serde_json::from_slice(&env.mock.settings().unwrap()).unwrap();
    assert_eq!(saved["transfer_conflict"].as_str(), Some("skip"));
    let is_skipped = |id: &str| {
        let row = find(&env, id);
        assert_eq!((row.state, row.note, row.percent), (TransferState::Done, skipped(), None));
        assert!(!row.actions.contains(&TransferAction::Reveal));
    };
    env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap();
    env.finish(&links(&env)[0], Err(FileError::Exists)).await;
    assert!(env.transfers.state().conflicts.is_empty());
    is_skipped(&row(&env, 0).id);

    env.set_conflict(ConflictPolicy::Ask).await;
    env.download(HOME, &["big.bin"], "/tmp/dl").await.unwrap();
    let conflict = conflict_of(&env, 1).await;
    env.transfers.resolve(conflict.id, ConflictChoice::Skip, false).unwrap();
    env.settle().await;
    is_skipped(&conflict.transfer);
    assert!(env.transfers.state().conflicts.is_empty());
    assert_eq!(links(&env).len(), 2);
    assert!(links(&env).iter().all(|link| !link.request.overwrite));
}

#[tokio::test]
async fn overwrite_applies_before_or_during_an_attempt() {
    for (name, late) in [("before", false), ("in flight", true)] {
        let env = env().await;
        if late {
            env.upload(&["/l/a.bin"], None).await.unwrap();
            assert!(!links(&env)[0].request.overwrite, "{name}");
        }
        env.set_conflict(ConflictPolicy::Overwrite).await;
        if late {
            env.finish(&links(&env)[0], Err(FileError::Exists)).await;
        } else {
            env.upload(&["/l/a.bin"], None).await.unwrap();
        }
        let request = links(&env)[usize::from(late)].request.clone();
        assert_eq!((request.remote.as_str(), request.overwrite), ("/home/mock/a.bin", true), "{name}");
        let state = env.transfers.state();
        assert_eq!(
            (state.rows[0].state, state.conflicts.len(), state.conflict),
            (TransferState::Running, 0, ConflictPolicy::Overwrite),
            "{name}"
        );
        let (app, _rec) = crate::testing::start(env.mock.clone(), "en-US").await;
        assert_eq!(app.transfers().state().conflict, ConflictPolicy::Overwrite, "{name}");
    }
}

#[tokio::test]
async fn conflicts_reject_answers_after_resolution_or_removal() {
    for (name, remove, answer) in [("removed", true, ConflictChoice::Overwrite), ("answered", false, ConflictChoice::Skip)] {
        let (env, _) = uploading().await;
        let conflict = conflict_of(&env, 0).await;
        assert!(!conflict.changed, "{name}");
        let waiting = env.transfers.state();
        assert_eq!((waiting.percent, waiting.remaining.as_str(), waiting.queued), (None, "", 1), "{name}");
        if remove {
            env.transfers.remove(conflict.transfer);
        } else {
            env.transfers.resolve(conflict.id.clone(), ConflictChoice::Overwrite, false).unwrap();
        }
        env.settle().await;
        assert_eq!(env.transfers.resolve(conflict.id, answer, false), failure("transfer-not-found"), "{name}");
        assert!(env.transfers.state().conflicts.is_empty(), "{name}");
        if remove {
            assert!(env.transfers.state().rows.is_empty() && links(&env).len() == 1, "{name}");
        } else {
            assert_eq!((links(&env).len(), row(&env, 0).state), (2, TransferState::Running), "{name}");
            assert!(links(&env)[1].stops().is_empty(), "{name}");
        }
    }
}

#[tokio::test]
async fn the_conflict_shows_both_sides() {
    let env = env().await;
    let remote = env.mock.remote(env.connection);
    remote.put_file("/home/mock/c.bin", 2048, TIME, 0o644);
    env.mock.set_local("/l/c.bin".into(), local(Kind::File));
    let dated = LocalEntry {
        modified: Some(TIME),
        ..local(Kind::File)
    };
    env.mock.set_local("/tmp/dl/c.bin".into(), dated);
    env.app.files().refresh(env.session.clone()).await.unwrap();
    let (big, small) = (format::bytes(2048), format::bytes(1000));
    let stats = || env.calls_of(method::FILES_STAT);

    env.upload(&["/l/c.bin"], None).await.unwrap();
    let upload = conflict_of(&env, 0).await;
    assert!(upload.existing.starts_with(&big) && upload.existing.contains(" · "), "{upload:?}");
    assert!(upload.incoming.starts_with(&small), "{upload:?}");
    env.transfers.remove(upload.transfer);

    env.download(HOME, &["c.bin"], "/tmp/dl").await.unwrap();
    let download = conflict_of(&env, 1).await;
    assert_eq!(download.target, "/tmp/dl/c.bin");
    assert!(download.existing.starts_with(&small) && download.existing.contains(" · "), "{download:?}");
    assert!(download.incoming.starts_with(&big) && download.incoming.contains(" · "), "{download:?}");
    env.transfers.remove(download.transfer);

    env.mock
        .fail_next(method::FILES_STAT, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
    env.upload(&["/l/c.bin"], None).await.unwrap();
    let failed = conflict_of(&env, 2).await;
    assert_eq!(failed.existing, "");
    assert!(failed.incoming.starts_with(&small), "{failed:?}");
    env.transfers.remove(failed.transfer);

    remote.set_route(1);
    let before = stats();
    env.upload(&["/l/c.bin"], None).await.unwrap();
    let moved = conflict_of(&env, 3).await;
    assert_eq!((moved.existing.as_str(), stats()), ("", before));
    assert!(moved.incoming.starts_with(&small), "{moved:?}");
}

#[tokio::test]
async fn cannot_replace_names_the_way_out() {
    let env = env().await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    env.finish(&links(&env)[0], Err(FileError::CannotReplace)).await;
    let state = env.transfers.state();
    assert_eq!(
        (state.rows[0].state, state.rows[0].status.as_str(), state.conflicts.len()),
        (TransferState::Failed, text("error-file-cannot-replace").as_str(), 0)
    );
}

fn tree(entries: &[(&str, Kind, u64)], skipped: &[&str]) -> Tree {
    Tree {
        entries: entries
            .iter()
            .map(|(path, kind, size)| TreeEntry {
                path: (*path).into(),
                kind: *kind,
                size: *size,
            })
            .collect(),
        skipped: skipped.iter().map(|path| (*path).into()).collect(),
    }
}

fn site() -> Tree {
    tree(&[("d", Kind::Dir, 0), ("d/x", Kind::File, 10), ("y", Kind::File, 20)], &["l"])
}

pub(crate) fn put_folder(env: &Env, root: &str, tree: Tree) {
    env.mock.set_local(root.into(), local(Kind::Dir));
    env.mock.set_local_tree(root.into(), tree);
}

async fn put_remote_folder(env: &Env) {
    let remote = env.mock.remote(env.connection);
    remote.put_file("/home/mock/a/d/x", 10, TIME, 0o644);
    remote.put_file("/home/mock/a/y", 20, TIME, 0o644);
    env.app.files().refresh(env.session.clone()).await.unwrap();
}

fn counted(env: &Env, call: &str) -> usize {
    env.mock.calls().iter().filter(|made| *made == call).count()
}

fn folder_name(name: &str, n: i64) -> String {
    render(Text::new("transfer-folder-name").arg("name", Arg::Str(name.into())).arg("n", Arg::Num(n)))
}

fn skipped_n(n: i64) -> String {
    render(Text::new("transfer-note-skipped").arg("n", Arg::Num(n)))
}

fn remotes(env: &Env) -> Vec<String> {
    links(env).iter().map(|link| link.request.remote.clone()).collect()
}

#[tokio::test]
async fn folder_transfers_keep_the_relative_paths_and_route() {
    for (name, local, remote) in [("upload", "/l/site", "/home/mock/site"), ("download", "/tmp/dl/a", "/home/mock/a")] {
        let env = env().await;
        if name == "upload" {
            upload_folder(&env, site()).await;
            let shown = row(&env, 0);
            assert_eq!(
                (shown.name, shown.size, shown.state),
                (folder_name("site", 2), format::bytes(30), TransferState::Running),
                "{name}"
            );
        } else {
            put_remote_folder(&env).await;
            env.download(HOME, &["a"], "/tmp/dl").await.unwrap();
            assert_eq!(env.mock.local_dirs(), [PathBuf::from(local), Path::new(local).join("d")], "{name}");
        }
        let route = env.mock.open_files(env.connection, false, None).await.unwrap().route();
        let links = links(&env);
        assert!(row(&env, 0).folder && links.len() == 2, "{name}");
        for (link, file) in links.iter().zip(["d/x", "y"]) {
            assert_eq!(link.request.local, Path::new(local).join(file), "{name}");
            assert_eq!(link.request.remote, format!("{remote}/{file}"), "{name}");
            assert_eq!(link.request.route.as_ref(), Some(&route), "{name}");
        }
    }
}

#[tokio::test]
async fn folder_uploads_skip_links_and_part_files_but_keep_empty_files() {
    let env = env().await;
    put_folder(&env, "/l/site", Tree::default());
    env.upload(&["/l/site"], None).await.unwrap();
    let empty = row(&env, 0);
    assert_eq!((empty.state, empty.percent), (TransferState::Done, Some(100)));
    assert!(links(&env).is_empty());
    assert_eq!(counted(&env, &format!("{} /home/mock/site", method::FILES_MAKE_DIR)), 1);

    assert_eq!(env.settled(&empty.id).await, TransferEnd::Done);
    let batch = env.transfers.state().batch.unwrap();
    assert_eq!(batch.completed, 1);
    put_folder(&env, "/l/links", tree(&[], &["l1", "l2"]));
    env.upload(&["/l/links"], None).await.unwrap();
    let only = row(&env, 0);
    assert_eq!((only.state, only.note), (TransferState::Done, skipped_n(2)));
    assert_eq!(env.transfers.state().batch, Some(batch));
    assert_eq!(env.settled(&only.id).await, TransferEnd::Skipped);
    assert_eq!(only.status, render(Text::new("ui-transfers-skipped")));
    assert_eq!(only.percent, None);
    assert!(links(&env).is_empty());

    let parts = [("a.rokan-part", Kind::File, 1), ("B.ROKAN-PART", Kind::File, 1), ("c", Kind::File, 1)];
    upload_folder(&env, tree(&parts, &[])).await;
    assert_eq!(remotes(&env), ["/home/mock/site/c"]);
    assert_eq!(row(&env, 0).note, skipped_n(2));
    put_folder(&env, "/l/zero", tree(&[("z", Kind::File, 0)], &[]));
    env.upload(&["/l/zero"], None).await.unwrap();
    assert_eq!(remotes(&env)[1..], ["/home/mock/zero/z"]);
}

#[tokio::test]
async fn a_destination_that_is_a_link_is_refused() {
    let env = env().await;
    let remote = env.mock.remote(env.connection);
    put_folder(&env, "/l/site", site());
    let refused = || {
        let failed = row(&env, 0);
        assert_eq!((failed.state, failed.status), (TransferState::Failed, text("error-file-exists")));
        assert!(links(&env).is_empty());
    };
    remote.put_link("/home/mock/site", "sub");
    env.upload(&["/l/site"], None).await.unwrap();
    refused();

    remote.put_dir("/home/mock/site");
    remote.put_link("/home/mock/site/d", "/home/mock/a");
    env.upload(&["/l/site"], None).await.unwrap();
    refused();

    remote.put_file("/home/mock/site/d", 5, TIME, 0o644);
    env.upload(&["/l/site"], None).await.unwrap();
    refused();

    put_remote_folder(&env).await;
    let linked = LocalEntry {
        link: true,
        ..local(Kind::Dir)
    };
    env.mock.set_local("/tmp/dl/a".into(), linked);
    env.download(HOME, &["a"], "/tmp/dl").await.unwrap();
    refused();
    assert_eq!(env.transfers.state().failed, 4);
}

#[tokio::test]
async fn a_directory_made_without_a_reply_is_used() {
    let env = env().await;
    env.mock.remote(env.connection).put_dir("/home/mock/site");
    put_folder(&env, "/l/site", site());
    env.mock
        .fail_next(method::FILES_MAKE_DIR, BackendError::File(FileError::Remote(SftpError::Timeout)));
    env.upload(&["/l/site"], None).await.unwrap();
    assert_eq!(remotes(&env), ["/home/mock/site/d/x", "/home/mock/site/y"]);
    assert_eq!(counted(&env, &format!("{} /home/mock/site", method::FILES_MAKE_DIR)), 1);

    put_folder(&env, "/l/other", site());
    env.mock
        .fail_next(method::FILES_MAKE_DIR, BackendError::File(FileError::Remote(SftpError::PermissionDenied)));
    env.upload(&["/l/other"], None).await.unwrap();
    let failed = row(&env, 1);
    assert_eq!((failed.state, failed.status), (TransferState::Failed, text("error-file-permission")));
    assert_eq!(links(&env).len(), 2);
}

#[tokio::test]
async fn a_folder_too_large_fails_and_lists_again_on_retry() {
    let env = env().await;
    put_folder(&env, "/l/site", site());
    env.mock.fail_next(method::LOCAL_TREE, BackendError::File(FileError::TooMany));
    env.upload(&["/l/site"], None).await.unwrap();
    let failed = row(&env, 0);
    assert_eq!((failed.state, failed.status), (TransferState::Failed, text("error-file-too-many")));
    assert!(links(&env).is_empty());
    env.transfers.retry(failed.id).unwrap();
    env.settle().await;
    assert_eq!(counted(&env, &format!("{} /l/site", method::LOCAL_TREE)), 2);
    assert_eq!(links(&env).len(), 2);
}

#[tokio::test]
async fn pausing_a_folder_that_is_still_listing_lists_again_on_resume() {
    use TransferState::{Paused, Running};
    let env = env().await;
    put_folder(&env, "/l/site", site());
    env.set_parallel(1).await;
    let gate = env.mock.gate(method::LOCAL_TREE, 1);
    let paths = vec!["/l/site".to_owned(), "/l/a.bin".to_owned()];
    env.transfers.upload(env.session.clone(), HOME.into(), env.visit(), paths, None).await.unwrap();
    gate.entered().await;
    let state = env.transfers.state();
    assert_eq!(env.states(), [TransferState::Preparing, TransferState::Queued]);
    assert_eq!(
        state.rows[0].actions,
        [TransferAction::Pause, TransferAction::Remove, TransferAction::CopyRemotePath]
    );
    assert_eq!(state.rows[0].status, text("transfer-status-preparing"));
    assert_eq!(state.summary, render(Text::new("transfer-summary-count").arg("n", Arg::Num(1))));
    assert!(links(&env).is_empty());
    let first = ids(&env.transfers.state());
    env.transfers.pause(first[0].clone());
    assert_eq!((find(&env, &first[0]).state, find(&env, &first[1]).state), (Paused, Running));
    gate.release();
    env.settle().await;
    assert_eq!(remotes(&env), ["/home/mock/a.bin"]);
    env.finish(&links(&env)[0], Ok(())).await;
    env.transfers.resume(first[0].clone());
    env.settle().await;
    assert_eq!(counted(&env, &format!("{} /l/site", method::LOCAL_TREE)), 2);
    assert_eq!(remotes(&env), ["/home/mock/a.bin", "/home/mock/site/d/x"]);
}

#[tokio::test]
async fn a_voided_listing_sends_no_more_requests() {
    for pause in [false, true] {
        let env = env().await;
        put_folder(&env, "/l/site", site());
        let gate = env.mock.gate(method::LOCAL_TREE, 1);
        env.transfers
            .upload(env.session.clone(), HOME.into(), env.visit(), vec!["/l/site".into()], None)
            .await
            .unwrap();
        gate.entered().await;
        let id = row(&env, 0).id;
        match pause {
            true => env.transfers.pause(id),
            false => env.transfers.remove(id),
        }
        let before = env.mock.calls().len();
        gate.release();
        env.settle().await;
        let later = env.mock.calls().split_off(before);
        assert!(
            later.iter().all(|made| !made.starts_with(method::OPEN_FILES) && !made.starts_with("files_")),
            "{later:?}"
        );
        assert!(links(&env).is_empty());
        assert_eq!(env.transfers.state().rows.is_empty(), !pause);
    }
}

#[tokio::test]
async fn a_folder_total_saturates() {
    let env = env().await;
    let remote = env.mock.remote(env.connection);
    remote.put_file("/home/mock/a/x", u64::MAX / 2 + 1, TIME, 0o644);
    remote.put_file("/home/mock/a/y", u64::MAX / 2 + 1, TIME, 0o644);
    env.app.files().refresh(env.session.clone()).await.unwrap();
    env.download(HOME, &["a"], "/tmp/dl").await.unwrap();
    assert_eq!(row(&env, 0).size, format::bytes(u64::MAX));
}

#[tokio::test]
async fn a_folder_expanded_on_another_route_fails() {
    let env = env().await;
    env.set_parallel(1).await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    put_folder(&env, "/l/site", site());
    env.upload(&["/l/site"], None).await.unwrap();
    env.mock.remote(env.connection).set_route(1);
    env.finish(&links(&env)[0], Ok(())).await;
    let failed = row(&env, 0);
    assert_eq!(
        (failed.state, failed.status, failed.folder),
        (TransferState::Failed, text("files-route-changed"), true)
    );
    assert!(!env.mock.calls().iter().any(|made| made.starts_with(method::FILES_MAKE_DIR)));
    assert_eq!(links(&env).len(), 1);
}

async fn paused_into_a_conflict(env: &Env) -> (String, String) {
    env.upload(&["/l/a.bin"], None).await.unwrap();
    let id = row(env, 0).id;
    links(env)[0].emit(started(1000, 0, None));
    env.transfers.pause(id.clone());
    env.finish(&links(env)[0], Err(FileError::Exists)).await;
    let state = env.transfers.state();
    assert_eq!((state.rows[0].state, state.conflicts.len()), (TransferState::Paused, 1));
    (id, state.conflicts[0].id.clone())
}

#[tokio::test]
async fn a_conflict_after_a_pause_keeps_the_row_paused() {
    let env = env().await;
    let (id, conflict) = paused_into_a_conflict(&env).await;
    env.transfers.resolve(conflict, ConflictChoice::Overwrite, false).unwrap();
    env.settle().await;
    assert_eq!((links(&env).len(), row(&env, 0).state), (1, TransferState::Paused));
    env.transfers.resume(id);
    env.settle().await;
    assert_eq!((links(&env).len(), links(&env)[1].request.overwrite), (2, true));

    let env = self::env().await;
    let (_, conflict) = paused_into_a_conflict(&env).await;
    env.transfers.resolve(conflict, ConflictChoice::Skip, false).unwrap();
    env.settle().await;
    let state = env.transfers.state();
    assert_eq!((state.rows[0].state, state.paused, links(&env).len()), (TransferState::Done, 0, 1));
}

fn files(names: &[&'static str], size: u64) -> Tree {
    let entries: Vec<(&str, Kind, u64)> = names.iter().map(|name| (*name, Kind::File, size)).collect();
    tree(&entries, &[])
}

async fn upload_folder(env: &Env, tree: Tree) -> String {
    put_folder(env, "/l/site", tree);
    env.upload(&["/l/site"], None).await.unwrap();
    env.transfers.state().rows.into_iter().find(|row| row.folder).unwrap().id
}

fn sited(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| format!("/home/mock/site/{name}")).collect()
}

fn issue(name: &str, id: &'static str) -> TransferIssue {
    TransferIssue {
        name: name.into(),
        reason: text(id),
    }
}

pub(super) fn refused_file() -> Result<(), FileError> {
    Err(FileError::Remote(SftpError::PermissionDenied))
}

#[tokio::test]
async fn folder_files_use_the_free_slots() {
    let env = env().await;
    let folder = upload_folder(&env, files(&["1", "2", "3", "4", "5"], 1)).await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    assert_eq!(remotes(&env), sited(&["1", "2", "3"]));
    for i in 0..2 {
        env.finish(&links(&env)[i], Ok(())).await;
    }
    assert_eq!(remotes(&env), sited(&["1", "2", "3", "4", "5"]));
    env.finish(&links(&env)[2], Ok(())).await;
    assert_eq!(remotes(&env)[5..], ["/home/mock/a.bin"]);
    for link in &links(&env)[3..] {
        finish(link, Ok(()));
    }
    env.settle().await;
    assert_eq!(find(&env, &folder).state, TransferState::Done);
    let detail = TransferDetail {
        files: 5,
        finished: 5,
        verified: false,
        skipped: Vec::new(),
        failures: Vec::new(),
    };
    assert_eq!(env.transfers.detail(folder), Some(detail));
}

#[tokio::test(start_paused = true)]
async fn folder_progress_counts_completed_files_and_excludes_skips() {
    for (name, skip, want) in [("complete", false, (15, Some(60), Some(25))), ("skip", true, (5, Some(50), Some(10)))] {
        let env = env().await;
        let folder = upload_folder(&env, tree(&[("a", Kind::File, 10), ("b", Kind::File, 20), ("c", Kind::File, 30)], &[])).await;
        env.transfers.select(Some(folder.clone()));
        assert_eq!(env.transfers.header().detail.unwrap().finished, 0);
        let link = |i: usize| links(&env)[i].clone();
        if skip {
            link(0).set_progress(10, 10);
            let conflict = conflict_of(&env, 0).await;
            env.transfers.resolve(conflict.id, ConflictChoice::Skip, false).unwrap();
            env.settle().await;
        } else {
            for (i, size) in [(0, 10), (1, 20), (2, 30)] {
                link(i).emit(started(size, 0, None));
            }
            env.finish(&link(0), Ok(())).await;
        }
        link(1).set_progress(5, 20);
        tick(&env.app).await;
        let shown = find(&env, &folder);
        assert_eq!((shown.moved, shown.total, shown.percent), want, "{name}");
        assert_eq!(env.transfers.header().detail.unwrap().finished, u32::from(!skip));
        if skip {
            assert_eq!(shown.size, format::bytes(50), "{name}");
            continue;
        }
        link(1).set_progress(10, 20);
        link(2).set_progress(6, 30);
        tick(&env.app).await;
        let shown = find(&env, &folder);
        assert_eq!((shown.rate, shown.speed), (8, speed(8)), "{name}");
        for i in [1, 2] {
            link(i).emit(TransferEvent::Verifying);
        }
        env.settle().await;
        assert_eq!(find(&env, &folder).state, TransferState::Running, "{name}");
    }
}

#[tokio::test]
async fn one_failed_file_does_not_stop_the_others() {
    let env = env().await;
    let folder = upload_folder(&env, site()).await;
    finish(&links(&env)[0], refused_file());
    env.finish(&links(&env)[1], Ok(())).await;
    let failed = find(&env, &folder);
    let status = Text::new("transfer-files-failed")
        .arg("n", Arg::Num(1))
        .arg("reason", Arg::Str(text("error-file-permission")));
    assert_eq!((failed.state, failed.status), (TransferState::Failed, render(status)));
    let detail = TransferDetail {
        files: 2,
        finished: 1,
        verified: false,
        skipped: vec!["l".into()],
        failures: vec![issue("d/x", "error-file-permission")],
    };
    assert_eq!(env.transfers.detail(folder.clone()), Some(detail));

    let made = env.calls_of(method::FILES_MAKE_DIR);
    env.transfers.retry(folder.clone()).unwrap();
    env.settle().await;
    assert_eq!(remotes(&env)[2..], sited(&["d/x"]));
    assert_eq!(counted(&env, &format!("{} /l/site", method::LOCAL_TREE)), 1);
    assert_eq!(env.calls_of(method::FILES_MAKE_DIR), made);
    env.finish(&links(&env)[2], Ok(())).await;
    assert_eq!(find(&env, &folder).state, TransferState::Done);
}

#[tokio::test]
async fn a_lost_connection_stops_the_folder_and_keeps_the_rest_pending() {
    let env = env().await;
    env.set_parallel(2).await;
    let folder = upload_folder(&env, files(&["a", "b", "c", "e"], 10)).await;
    env.upload(&["/l/a.bin"], None).await.unwrap();
    links(&env)[1].emit(started(10, 0, None));
    env.finish(&links(&env)[0], Err(FileError::Remote(SftpError::Closed))).await;
    assert_eq!(links(&env)[1].stops(), [true]);
    let mut expected = sited(&["a", "b"]);
    expected.push("/home/mock/a.bin".into());
    assert_eq!(remotes(&env), expected);
    let stopped = find(&env, &folder);
    assert_eq!((stopped.state, stopped.status), (TransferState::Failed, text("error-file-closed")));
    assert_eq!(stopped.actions[0], TransferAction::Retry);

    env.finish(&links(&env)[2], Ok(())).await;
    assert_eq!(links(&env).len(), 3);
    env.transfers.retry(folder.clone()).unwrap();
    env.settle().await;
    for i in [3, 4] {
        env.finish(&links(&env)[i], Ok(())).await;
    }
    assert_eq!(remotes(&env)[3..], sited(&["a", "b", "c", "e"]));
    for link in &links(&env)[5..] {
        finish(link, Ok(()));
    }
    env.settle().await;
    assert_eq!(find(&env, &folder).state, TransferState::Done);
}

#[tokio::test]
async fn a_lost_connection_stops_the_folder_before_its_attempt_ended() {
    let env = env().await;
    env.set_parallel(2).await;
    let folder = upload_folder(&env, files(&["a", "b", "c", "e"], 10)).await;
    let gate = env.mock.gate(method::STOP_TRANSFER, env.calls_of(method::STOP_TRANSFER) + 1);
    finish(&links(&env)[0], Err(FileError::Remote(SftpError::Closed)));
    finish(&links(&env)[1], Ok(()));
    gate.entered().await;
    let finished = || env.transfers.detail(folder.clone()).unwrap().finished;
    tokio::time::timeout(Duration::from_secs(10), env.rec.until(|_| finished() == 1))
        .await
        .expect("the second file ended");
    env.transfers.set_parallel(2).await.unwrap();
    assert_eq!(remotes(&env), sited(&["a", "b"]));
    assert_eq!(env.app.activity().state().unread_alerts, 0);
    gate.release();
    env.settle().await;
    assert_eq!(remotes(&env), sited(&["a", "b"]));
    let activity = env.app.activity().state();
    assert_eq!(
        (activity.unread_alerts, activity.entries[0].kind),
        (1, crate::activity::ActivityKind::TransferFailed)
    );
    let stopped = find(&env, &folder);
    assert_eq!((stopped.state, stopped.status), (TransferState::Failed, text("error-file-closed")));
}

#[tokio::test]
async fn conflicts_in_a_folder_are_answered_together() {
    let env = env().await;
    let folder = upload_folder(&env, files(&["a", "b", "c", "d"], 10)).await;
    finish(&links(&env)[0], Err(FileError::Exists));
    finish(&links(&env)[1], Err(FileError::Exists));
    env.finish(&links(&env)[2], Ok(())).await;
    let conflicts = env.transfers.state().conflicts;
    assert_eq!((conflicts.len(), conflicts[0].more), (1, 1));
    let late = links(&env)[3].clone();
    assert_eq!((late.request.remote.clone(), late.request.overwrite), (sited(&["d"])[0].clone(), false));

    env.transfers.resolve(conflicts[0].id.clone(), ConflictChoice::Overwrite, true).unwrap();
    env.settle().await;
    assert_eq!(remotes(&env)[4..], sited(&["a", "b"]));
    assert!(links(&env)[4..].iter().all(|link| link.request.overwrite));
    assert!(env.transfers.state().conflicts.is_empty());

    env.finish(&late, Err(FileError::Exists)).await;
    assert!(env.transfers.state().conflicts.is_empty());
    let again = links(&env)[6].clone();
    assert_eq!((again.request.remote.clone(), again.request.overwrite), (sited(&["d"])[0].clone(), true));
    for link in &links(&env)[4..] {
        finish(link, Ok(()));
    }
    env.settle().await;
    assert_eq!(find(&env, &folder).state, TransferState::Done);
}

#[tokio::test]
async fn a_late_answer_does_not_hit_the_next_conflict() {
    let env = env().await;
    let folder = upload_folder(&env, files(&["a", "b"], 10)).await;
    finish(&links(&env)[0], Err(FileError::Exists));
    env.finish(&links(&env)[1], Err(FileError::Exists)).await;
    let c1 = env.transfers.state().conflicts[0].id.clone();
    env.transfers.resolve(c1.clone(), ConflictChoice::Skip, false).unwrap();
    env.settle().await;
    let next = env.transfers.state().conflicts;
    assert_eq!((next.len(), next[0].more), (1, 0));
    assert_ne!(next[0].id, c1);
    assert_eq!(env.transfers.resolve(c1, ConflictChoice::Overwrite, false), failure("transfer-not-found"));
    env.settle().await;
    assert_eq!(env.transfers.state().conflicts, next);
    assert_eq!((links(&env).len(), find(&env, &folder).state), (2, TransferState::Waiting));
}

#[tokio::test]
async fn a_row_that_chose_skip_is_not_overwritten_by_the_setting() {
    let env = env().await;
    env.set_parallel(1).await;
    let folder = upload_folder(&env, files(&["a", "b", "c"], 10)).await;
    let conflict = conflict_of(&env, 0).await;
    env.transfers.resolve(conflict.id, ConflictChoice::Skip, true).unwrap();
    env.settle().await;
    env.set_conflict(ConflictPolicy::Overwrite).await;
    for i in [1, 2] {
        assert!(!links(&env)[i].request.overwrite);
        env.finish(&links(&env)[i], Err(FileError::Exists)).await;
    }
    assert_eq!((links(&env).len(), find(&env, &folder).state), (3, TransferState::Done));
    assert_eq!(env.settled(&folder).await, TransferEnd::Skipped);
    assert_eq!(env.transfers.state().batch, None);
    assert_eq!(find(&env, &folder).status, render(Text::new("ui-transfers-skipped")));
    assert_eq!(env.transfers.detail(folder).unwrap().skipped, ["a", "b", "c"]);
}

#[tokio::test]
async fn names_differing_only_by_case_are_not_downloaded_over_each_other() {
    let env = env().await;
    env.set_parallel(6).await;
    let remote = env.mock.remote(env.connection);
    for path in ["Report", "report", "d/x", "D/x"] {
        remote.put_file(&format!("{HOME}/a/{path}"), 1, TIME, 0o644);
    }
    env.app.files().refresh(env.session.clone()).await.unwrap();
    env.download(HOME, &["a"], "/tmp/dl").await.unwrap();
    let folder = row(&env, 0);
    let detail = env.transfers.detail(folder.id).unwrap();
    if cfg!(any(target_os = "macos", windows)) {
        assert_eq!(remotes(&env), ["/home/mock/a/D/x", "/home/mock/a/Report"]);
        assert_eq!((folder.note, detail.skipped), (skipped_n(2), vec!["d/x".to_owned(), "report".to_owned()]));
    } else {
        assert_eq!(remotes(&env).len(), 4);
    }
    let downloads = links(&env).len();
    for link in links(&env) {
        finish(&link, Ok(()));
    }
    env.settle().await;
    let local = [
        ("D", Kind::Dir, 0),
        ("D/x", Kind::File, 1),
        ("Report", Kind::File, 1),
        ("d", Kind::Dir, 0),
        ("d/x", Kind::File, 1),
        ("report", Kind::File, 1),
    ];
    upload_folder(&env, tree(&local, &[])).await;
    assert_eq!(remotes(&env)[downloads..], sited(&["D/x", "Report", "d/x", "report"]));
}

#[tokio::test]
async fn a_conflict_can_still_be_answered_after_another_file_failed() {
    let env = env().await;
    let folder = upload_folder(&env, files(&["a", "b"], 10)).await;
    finish(&links(&env)[1], refused_file());
    let conflict = conflict_of(&env, 0).await;
    assert_eq!(find(&env, &folder).state, TransferState::Waiting);
    env.transfers.resolve(conflict.id, ConflictChoice::Skip, false).unwrap();
    env.settle().await;
    assert_eq!(find(&env, &folder).state, TransferState::Failed);
    assert_eq!(env.transfers.detail(folder).unwrap().skipped, ["a"]);
}

#[tokio::test]
async fn pausing_a_folder_keeps_each_part() {
    let env = env().await;
    let folder = upload_folder(&env, files(&["a", "b", "c"], 10)).await;
    for link in links(&env) {
        link.emit(started(10, 0, None));
    }
    env.transfers.pause(folder.clone());
    env.settle().await;
    assert!(links(&env).iter().all(|link| link.stops() == [true]));
    assert_eq!(find(&env, &folder).state, TransferState::Paused);
    env.transfers.resume(folder);
    env.settle().await;
    assert_eq!(remotes(&env)[3..], sited(&["a", "b", "c"]));
}

#[tokio::test]
async fn removing_a_folder_discards_the_parts_it_started() {
    let env = env().await;
    env.set_parallel(1).await;
    let folder = upload_folder(&env, files(&["a", "b", "c"], 10)).await;
    links(&env)[0].emit(started(10, 0, None));
    env.finish(&links(&env)[0], refused_file()).await;
    assert_eq!(links(&env).len(), 2);
    env.transfers.remove(folder);
    env.settle().await;
    assert_eq!(links(&env)[1].stops(), [false]);
    assert_eq!(env.mock.discards(), [links(&env)[0].request.clone()]);
    assert_eq!(links(&env).len(), 2);
}

#[cfg(feature = "mock")]
mod mock_controls {
    use super::{HOME, failure};
    use crate::app::{App, BootState};
    use crate::backend::mock::{MockScenario, MockTransferStep, SHOWCASE_HOSTS};
    use crate::testing::{Recorder, settle, system};
    use crate::transfers::{ConflictPolicy, TransferRow, TransferState};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    async fn showcase() -> (Arc<App>, Arc<Recorder>, String) {
        let rec = Arc::new(Recorder::default());
        let app = App::mock(MockScenario::Showcase, rec.clone());
        app.start(system("en-US"));
        until(&rec, || app.state().boot != BootState::Starting).await;
        let session = app.sessions().connect(SHOWCASE_HOSTS[0].to_string());
        settle(&app).await;
        app.files().open(session.clone()).await.unwrap();
        (app, rec, session)
    }

    fn visit(app: &App, session: &str) -> u64 {
        app.files().state(session.to_owned()).visit
    }

    async fn download_notes(app: &App, session: &str) {
        let rows = vec!["notes.txt".to_owned()];
        let visit = visit(app, session);
        app.transfers()
            .download(session.to_owned(), HOME.into(), visit, rows, "/tmp/dl".into())
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.mock_transfers() < 1 {
            assert!(Instant::now() < deadline, "the download never started a transfer");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(app.mock_transfers(), 1);
    }

    fn first(app: &App) -> TransferRow {
        app.transfers().state().rows[0].clone()
    }

    async fn until(rec: &Recorder, cond: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(5), rec.until(|_| cond()))
            .await
            .expect("not reached within 5 s");
    }

    #[tokio::test]
    async fn mock_transfer_step_drives_a_row() {
        let (app, rec, session) = showcase().await;
        assert_eq!(app.mock_transfers(), 0);
        assert!(!app.mock_transfer_step(0, MockTransferStep::Done));
        download_notes(&app, &session).await;
        assert!(!app.mock_transfer_step(1, MockTransferStep::Done));
        assert!(app.mock_transfer_step(0, MockTransferStep::Started { total: 100, offset: 68 }));
        until(&rec, || first(&app).percent == Some(68)).await;
        assert_eq!(first(&app).state, TransferState::Running);

        let mut samples = app.sessions().samples();
        samples.borrow_and_update();
        for _ in 0..2 {
            tokio::time::timeout(Duration::from_secs(5), samples.changed()).await.unwrap().unwrap();
        }
        settle(&app).await;
        assert_eq!(first(&app).percent, Some(68));

        assert!(app.mock_transfer_step(0, MockTransferStep::Done));
        until(&rec, || first(&app).state == TransferState::Done).await;
    }

    #[tokio::test]
    async fn mock_local_lets_an_upload_enqueue() {
        let (app, _rec, session) = showcase().await;
        let transfers = app.transfers();
        let upload = || transfers.upload(session.clone(), HOME.into(), visit(&app, &session), vec!["/tmp/a.txt".into()], None);
        assert_eq!(upload().await, failure("error-file-local-not-found"));
        assert!(app.transfers().state().rows.is_empty());
        assert!(app.mock_local("/tmp/a.txt".into(), 10));
        upload().await.unwrap();
        let rows = app.transfers().state().rows;
        assert_eq!((rows.len(), rows[0].name.as_str(), rows[0].total), (1, "a.txt", Some(10)));
    }

    #[tokio::test]
    async fn an_exists_step_raises_a_conflict() {
        let (app, rec, session) = showcase().await;
        assert_eq!(app.transfers().state().conflict, ConflictPolicy::Ask);
        download_notes(&app, &session).await;
        assert!(app.mock_transfer_step(0, MockTransferStep::Exists));
        until(&rec, || first(&app).state == TransferState::Waiting).await;
        assert_eq!(app.transfers().state().conflicts.len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn header_keeps_hidden_selection_and_versions_progress() {
    let (env, link) = uploading().await;
    let t = &env.transfers;
    let before = t.header();
    let id = t.rows(TransferList::Panel, 0, 1).rows[0].id.clone();
    t.select(Some(id.clone()));
    t.toggle(TransferGroup::Running);
    let selected = t.header();
    assert_eq!(selected.collapsed, [TransferGroup::Running]);
    assert_eq!(selected.version, before.version);
    assert_eq!(selected.detail, t.detail(id.clone()));
    link.emit(started(1000, 0, None));
    tick(&env.app).await;
    let live = t.header();
    link.set_progress(500, 1000);
    tick(&env.app).await;
    let after = t.header();
    assert_ne!(live.version, after.version);
    assert_ne!(live.page.blocks, after.page.blocks);
    assert_eq!(after.version, t.rows(TransferList::Page, 0, 1).version);
    assert_eq!(t.row(id.clone()).unwrap().moved, 500);
    t.expand();
    t.set_filter(TransferFilter {
        query: "hidden".into(),
        ..Default::default()
    });
    let filtered = t.header();
    assert!(filtered.collapsed.is_empty());
    assert_eq!((filtered.page.shown_count, filtered.panel.shown_count), (0, 1));
    assert_eq!(filtered.selected.as_ref(), Some(&id));
    assert_eq!(filtered.detail, t.detail(id.clone()));
    assert_eq!(after.panel.blocks, filtered.panel.blocks);
    t.select(None);
    assert!(t.header().detail.is_none() && t.row(id.clone()).is_some());
    t.select(Some(id.clone()));
    t.remove(id);
    assert!(t.header().selected.is_none());
    assert!(t.header().detail.is_none());
}

#[tokio::test]
async fn reveal_clears_only_what_hides_the_row() {
    let (env, _link) = uploading().await;
    let t = &env.transfers;
    let id = row(&env, 0).id;
    let query = |query: &str| TransferFilter {
        query: query.into(),
        ..Default::default()
    };
    let done = TransferFilter {
        scope: TransferScope::Done,
        ..Default::default()
    };
    for (filter, kept) in [(query("a.bin"), true), (query("hidden"), false), (done, false)] {
        t.select(None);
        t.set_filter(filter.clone());
        for group in [TransferGroup::Running, TransferGroup::Done] {
            t.toggle(group);
        }
        let before = env.rec.changed().len();
        t.reveal(id.clone());
        assert_eq!(env.rec.changed()[before..], [ModelId::Transfers]);
        let header = t.header();
        assert_eq!(header.selected.as_ref(), Some(&id));
        assert_eq!(header.collapsed, [TransferGroup::Done]);
        assert_eq!(header.filter, if kept { filter } else { TransferFilter::default() });
        assert_eq!(header.page.selected_index, Some(0));
        t.expand();
    }
    t.remove(id.clone());
    let before = env.rec.changed().len();
    t.reveal(id);
    assert_eq!(env.rec.changed().len(), before);
}

#[tokio::test]
async fn only_the_pending_conflict_can_be_deferred_or_answered() {
    let env = env().await;
    env.upload(&FIVE[..2], None).await.unwrap();
    let t = &env.transfers;
    for link in &links(&env)[..2] {
        env.finish(link, Err(FileError::Exists)).await;
    }
    let conflicts = t.state().conflicts;
    let (a, b) = (&conflicts[0], &conflicts[1]);
    t.defer_conflict(b.id.clone());
    assert_eq!(t.header().pending.as_ref(), Some(a));
    t.defer_conflict(a.id.clone());
    assert_eq!(t.header().pending.as_ref(), Some(b));
    assert!(t.resolve(a.id.clone(), ConflictChoice::Overwrite, false).is_err());
    t.defer_conflict(b.id.clone());
    assert!(t.header().pending.is_none());
    t.show_conflict(a.transfer.clone());
    assert_eq!(t.header().pending.as_ref(), Some(a));
    t.resolve(a.id.clone(), ConflictChoice::Skip, false).unwrap();
    assert!(t.header().pending.is_none());
    t.remove(b.transfer.clone());
    assert!(t.header().pending.is_none());
    assert!(t.inner.lock().deferred.is_empty());
}

#[tokio::test(start_paused = true)]
async fn progress_keeps_the_untouched_transfer_block() {
    let env = env().await;
    env.set_parallel(1).await;
    let paths: Vec<_> = (0..=200).map(|i| format!("/l/{i}.bin")).collect();
    for path in &paths {
        env.mock.set_local(path.into(), local(Kind::File));
    }
    env.upload(&paths.iter().map(String::as_str).collect::<Vec<_>>(), None).await.unwrap();
    let t = &env.transfers;
    let link = &links(&env)[0];
    link.emit(started(1000, 0, None));
    tick(&env.app).await;
    let old = t.header();
    link.set_progress(400, 1000);
    tick(&env.app).await;
    let next = t.header();
    assert_eq!(old.revision, next.revision);
    assert_ne!(old.page.blocks[0], next.page.blocks[0]);
    assert_eq!(old.page.blocks[1], next.page.blocks[1]);
    assert_eq!(t.rows(TransferList::Page, 200, 200).rows.len(), 1);
    assert_eq!(t.overview_rows(0, 1).rows[0].moved, 400);
    let translated = t.header_in("zh-Hans");
    assert_eq!(translated.revision, next.revision);
    assert_ne!(translated.version, next.version);
    assert_ne!(translated.page.blocks[1], next.page.blocks[1]);
}

#[tokio::test(start_paused = true)]
async fn batch_serial_is_consumed_before_visibility_and_preference_checks() {
    use crate::app::NoticeSource;
    let env = env().await;
    let diff = |shown| env.app.notice_diff(NoticeSource::Batch, shown);
    for (i, (on, shown)) in [(true, true), (false, false), (true, false)].into_iter().enumerate() {
        env.app.settings().set_transfer_notice(on).await.unwrap();
        env.upload(&FIVE[i..=i], None).await.unwrap();
        env.finish(&links(&env)[i], Ok(())).await;
        let change = diff(shown);
        assert_eq!(change.post.len(), usize::from(on && !shown));
        assert!(change.withdraw.is_empty());
        env.app.settings().set_transfer_notice(true).await.unwrap();
        assert!(diff(false).post.is_empty());
    }
}

#[test]
fn download_names_keep_posix_boundaries() {
    for (path, unix, windows) in [
        ("name.txt", true, true),
        ("sub/文件", true, true),
        (r"a\b", true, false),
        (r"sub/..\x", true, false),
        ("sub/C:x", true, false),
        ("C:/x", true, false),
        ("sub/name.", true, false),
        ("CON", true, false),
        ("sub/prn.txt", true, false),
        ("Aux.dat/log", true, false),
        ("nUL .txt", true, false),
        ("COM1", true, false),
        ("COM¹.txt", true, false),
        ("cOm² .bak", true, false),
        ("dir/COM³/a", true, false),
        ("LPT¹", true, false),
        ("lpt².log", true, false),
        ("logs/Lpt³.txt", true, false),
        ("COM⁴/LPT¹0", true, true),
        ("cOm9.bak.zip", true, false),
        ("Lpt1/log", true, false),
        ("logs/lpt9.txt", true, false),
        ("COM0/COM10/lpt0/lpt10", true, true),
        ("console/printer/auxiliary/null", true, true),
        (".con/name.nul", true, true),
        ("sub/.. /x", true, false),
        ("/x", false, false),
        ("sub/../x", false, false),
    ] {
        assert_eq!(download_relative(path, false), unix, "{path}");
        assert_eq!(download_relative(path, true), windows, "{path}");
    }
}

#[test]
fn typed_paths_accept_posix_on_any_host() {
    assert_eq!(typed_paths(vec!["/tmp/a b".into()]).unwrap(), "/tmp/a\\ b ");
    assert!(typed_paths(vec![r"C:\x".into()]).is_err());
}

#[test]
fn typed_local_paths_quote_per_shell() {
    use crate::settings::LocalShell::*;
    for paths in [vec![r"C:\%TEMP%\a.txt".into()], vec![r"C:\%one".into(), r"D:\two%".into()]] {
        assert!(typed_local_paths(paths, Cmd).is_err());
    }
    for (shell, expected) in [
        (Auto, "'C:\\a b' 'D:\\c''d' "),
        (PowerShell, "'C:\\a b' 'D:\\c''d' "),
        (Cmd, "\"C:\\a b\" \"D:\\c'd\" "),
        (Wsl, "/mnt/c/a\\ b /mnt/d/c\\'d "),
    ] {
        assert_eq!(typed_local_paths(vec![r"C:\a b".into(), r"D:\c'd".into()], shell).unwrap(), expected);
        for bad in ["a", "C:x", "/x", "C:\\x\n", "C:\\a\"b"] {
            assert!(typed_local_paths(vec![bad.into()], shell).is_err());
        }
    }
    assert_eq!(typed_local_paths(vec![r"\\host\share\x".into()], Cmd).unwrap(), "\"\\\\host\\share\\x\" ");
    assert!(typed_local_paths(vec![r"\\host\share\x".into()], Wsl).is_err());
}

#[test]
fn local_folder_uses_platform_separator() {
    for (separator, dir) in [('/', "~/Downloads/"), ('\\', "~\\Downloads\\")] {
        assert_eq!(folder(dir, separator), dir);
        assert_eq!(folder(&dir[..dir.len() - 1], separator), dir);
    }
}

#[test]
fn clicking_transfer_sort_returns_to_default() {
    let mut sort = None;
    for expected in [Some(true), Some(false), None, Some(true)] {
        sort = next_transfer_sort(sort, "name".into());
        assert_eq!(sort.as_ref().map(|s| s.ascending), expected);
    }
    assert!(next_transfer_sort(sort, "size".into()).unwrap().ascending);
}

#[test]
fn bulk_pause_has_priority_and_idle_is_disabled() {
    for (pausable, paused, resume, enabled) in [(0, 0, false, false), (1, 1, false, true), (0, 1, true, true)] {
        let action = transfer_bulk(pausable, paused);
        assert_eq!((action.resume, action.enabled), (resume, enabled));
    }
}

#[test]
fn transfer_summary_skips_missing_rates() {
    assert_eq!(transfer_summary("1 MB/s", "", "soon", "en"), "Download 1 MB/s · Pending soon");
    assert!(transfer_summary("", "", "", "en").is_empty());
}

#[test]
fn a_changed_target_never_offers_apply_to_rest() {
    for (others, changed, want) in [(false, false, false), (true, true, false), (true, false, true)] {
        assert_eq!(offer_rest(others, changed), want);
    }
}

#[test]
fn finish_uses_the_rounded_up_eta_and_rejects_overflow() {
    assert_eq!(transfer_finish(Some(10), 3, 2, 0), Some(4));
    for total in [u64::MAX, i64::MAX as u64 + 2, i64::MAX as u64, 1 << 40] {
        assert!(transfer_finish(Some(total), 0, 1, 20).is_none());
    }
    assert!(transfer_finish(Some(10), 0, 0, 0).is_none());
    assert!(transfer_rate_text(5).contains('5'));
}

#[test]
fn an_amount_names_a_shared_unit_once() {
    for (moved, total, text) in [
        (1 << 20, Some(3 << 20), "1.0 / 3.0 MB"),
        (1 << 10, Some(3 << 20), "1.0 KB / 3.0 MB"),
        (1 << 20, Some(1 << 20), "1.0 MB"),
        (1 << 20, None, "1.0 MB"),
    ] {
        assert_eq!(transfer_amount(moved, total), text);
    }
}

#[test]
fn waiting_and_failed_transfers_have_distinct_tones() {
    assert_eq!(transfer_tone(TransferState::Waiting), TransferTone::Warning);
    assert_eq!(transfer_tone(TransferState::Failed), TransferTone::Alert);
}

#[tokio::test]
async fn an_answer_for_the_rest_leaves_out_files_that_had_already_failed() {
    let denied = || Err(FileError::Remote(SftpError::PermissionDenied));
    for withdrawn in [false, true] {
        let env = env().await;
        env.set_parallel(1).await;
        let folder = upload_folder(&env, files(&["a", "b", "c"], 10)).await;
        env.finish(&links(&env)[0], denied()).await;
        env.finish(&links(&env)[1], Err(FileError::Exists)).await;
        if withdrawn {
            env.finish(&links(&env)[2], denied()).await;
        }
        let conflict = env.transfers.state().conflicts.remove(0);
        assert_eq!(conflict.others, !withdrawn);
        env.transfers.resolve(conflict.id, ConflictChoice::Overwrite, true).unwrap();
        env.settle().await;
        let mut sent = 4;
        if !withdrawn {
            env.finish(&links(&env)[2], Err(FileError::Exists)).await;
            env.finish(&links(&env)[3], Ok(())).await;
            sent = 5;
        }
        env.finish(&links(&env)[sent - 1], Ok(())).await;
        assert!(links(&env)[3..].iter().all(|link| link.request.overwrite));

        env.transfers.retry(folder.clone()).unwrap();
        env.settle().await;
        env.finish(&links(&env)[sent], Err(FileError::Exists)).await;
        assert!(links(&env)[sent..].iter().all(|link| !link.request.overwrite), "withdrawn: {withdrawn}");
        assert_eq!(env.transfers.state().conflicts[0].name, "a", "withdrawn: {withdrawn}");
    }
}

#[tokio::test]
async fn an_answer_for_the_rest_keeps_the_answer_a_file_already_has() {
    for more in [true, false] {
        let env = env().await;
        env.set_parallel(1).await;
        let names = if more { &["a", "b", "c", "d"][..] } else { &["a", "b", "c"] };
        upload_folder(&env, files(names, 10)).await;
        for i in 0..2 {
            env.finish(&links(&env)[i], Err(FileError::Exists)).await;
        }
        let answer = |choice, rest| {
            let conflict = env.transfers.state().conflicts.remove(0);
            env.transfers.resolve(conflict.id, choice, rest).unwrap();
            conflict.others
        };
        assert!(answer(ConflictChoice::Overwrite, false));
        if !more {
            env.finish(&links(&env)[2], Ok(())).await;
        }
        assert_eq!(answer(ConflictChoice::Skip, true), more);
        env.settle().await;
        if more {
            env.finish(&links(&env)[2], Err(FileError::Exists)).await;
        }
        let kept = links(&env)[3].clone();
        assert_eq!(
            (kept.request.remote.clone(), kept.request.overwrite),
            (sited(&["a"])[0].clone(), true),
            "{more}"
        );
        env.finish(&kept, Ok(())).await;
        if more {
            assert_eq!(links(&env)[4].request.remote, sited(&["d"])[0]);
            env.finish(&links(&env)[4], Err(FileError::Exists)).await;
        }
        let state = env.transfers.state();
        assert_eq!((state.conflicts.len(), state.rows[0].state), (0, TransferState::Done), "{more}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_toolbar_summary_reads_the_published_transfers() {
    let env = env().await;
    assert_eq!(env.transfers.header().toolbar_summary, "");
    env.download(HOME, &["b.txt"], "/tmp/dl").await.unwrap();
    env.upload(&["/l/a.bin"], None).await.unwrap();
    let [down, up] = [&links(&env)[0], &links(&env)[1]].map(Arc::clone);
    for link in [&down, &up] {
        link.emit(started(100_000, 0, None));
    }
    for step in 1..=5 {
        down.set_progress(step * 1000, 100_000);
        up.set_progress(step * 4000, 100_000);
        tick(&env.app).await;
    }
    let labels = ["ui-transfers-download", "ui-transfers-upload", "ui-transfers-remaining"].map(text);
    let values = [speed(1000), speed(4000), env.transfers.state().remaining];
    let parts: Vec<_> = labels.iter().zip(&values).map(|(label, value)| format!("{label} {value}")).collect();
    assert_eq!(env.transfers.header().toolbar_summary, parts.join(" · "));
}

#[tokio::test]
async fn sending_to_a_windows_terminal_quotes_a_native_path() {
    let env = with_tmp().await;
    let remote = env.mock.remote(env.connection);
    remote.windows(true);
    remote.ignore_modes();
    remote.set_home("/C:/Users/O'Brien");
    let task = env.sending(&env.session, &["/l/a.bin"]).await;
    let path = links(&env)[0].request.remote.clone();
    assert!(in_private_dir(&path, "/C:/Users/O'Brien/.rokan-"), "{path}");
    assert_eq!(private_dirs(&env).len(), 1);
    finish(&links(&env)[0], Ok(()));
    assert_eq!(sent(task).await.unwrap(), format!("\"{}\" ", path[1..].replace('/', "\\")));
    for home in ["/C:/Users/a$b", "/C:/Users/a%b", "/C:/Users/a`b"] {
        remote.set_home(home);
        assert_eq!(env.send(&env.session, &["/l/a.bin"]).await, failure("error-file-invalid"), "{home}");
    }
    assert_eq!(links(&env).len(), 1);
}

#[tokio::test]
async fn a_folder_with_a_name_windows_cannot_have_is_refused_as_a_whole() {
    for name in [r"..\outside", "a:b", r"deep/a\b"] {
        for on in [true, false] {
            let env = env().await;
            env.mock.remote(env.connection).windows(on);
            env.mock.remote(env.connection).put_dir("/home/mock/site/ok");
            upload_folder(
                &env,
                tree(
                    &[("ok", Kind::Dir, 0), ("deep", Kind::Dir, 0), (name, Kind::Dir, 0), ("y", Kind::File, 20)],
                    &[],
                ),
            )
            .await;
            let made = env.mock.calls().iter().any(|call| call.starts_with(method::FILES_MAKE_DIR));
            assert_eq!((made, links(&env).len()), (!on, usize::from(!on)), "{name}");
            if on {
                let failed = row(&env, 0);
                assert_eq!((failed.state, failed.status), (TransferState::Failed, text("error-file-invalid")), "{name}");
            }
        }
    }
}
