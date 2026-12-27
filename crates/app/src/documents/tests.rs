use super::*;
use crate::backend::mock::{MockRemote, method};
use crate::testing::until;
use crate::transfers::tests::{Env, HOME, TIME, env};
use encoding_rs::GBK;
use rokan_core::ssh::SftpError;
use std::time::Duration;
use tokio::time::Instant;

pub(super) const CONF: &str = "/home/mock/a.conf";

pub(super) struct Test {
    pub(super) env: Env,
    pub(super) remote: Arc<MockRemote>,
}

async fn test(content: impl Into<Vec<u8>>, mode: u32) -> Test {
    let env = env().await;
    let remote = env.mock.remote(env.connection);
    remote.put_content(CONF, content, TIME, mode);
    env.app.files().refresh(env.session.clone()).await.unwrap();
    Test { env, remote }
}

pub(super) async fn large(put: impl FnOnce(&MockRemote)) -> (Test, Arc<Document>) {
    let t = test("", 0o644).await;
    put(&t.remote);
    t.env.app.files().refresh(t.env.session.clone()).await.unwrap();
    let document = t.open().await;
    (t, document)
}

impl Test {
    fn ask(&self, row: &str) -> Result<Arc<Document>, AppError> {
        let place = FilesPlace {
            session: self.env.session.clone(),
            dir: HOME.into(),
            visit: self.env.visit(),
        };
        self.env.app.documents().open(place, row.into())
    }

    async fn open(&self) -> Arc<Document> {
        let document = self.ask("a.conf").unwrap();
        loaded(&document).await;
        document
    }

    fn count(&self, op: &str) -> u32 {
        self.env.mock.count(op)
    }

    fn written(&self) -> String {
        String::from_utf8(self.remote.content(CONF).unwrap()).unwrap()
    }
}

pub(super) async fn loaded(document: &Document) {
    until("the document is loaded", || document.state().status != DocumentStatus::Loading).await;
}

fn all(document: &Document) -> String {
    let (mut text, mut seen, mut pieces) = (String::new(), 0, 0);
    while let Some(piece) = document.text(seen, pieces) {
        if piece.revision != seen {
            (seen, pieces) = (piece.revision, 0);
            text.clear();
        }
        text.push_str(&piece.text);
        pieces += 1;
        if piece.done {
            return text;
        }
    }
    panic!("the text has no end");
}

fn message(id: &'static str) -> String {
    i18n::t(id)
}

fn save_failed(reason: Text) -> Option<DocumentProblem> {
    Some(DocumentProblem::Failed {
        message: i18n::tf("document-save-failed", &[("reason", Arg::Str(reason.render(i18n::current_tag())))]),
    })
}

fn closed() -> BackendError {
    BackendError::File(FileError::Remote(SftpError::Closed))
}

#[tokio::test(start_paused = true)]
async fn a_file_opens_in_two_round_trips() {
    let t = test("a\nb\n", 0o644).await;
    let sessions = t.count(method::OPEN_FILES);
    t.remote.delay(Duration::from_millis(100));
    let start = Instant::now();
    let document = t.ask("a.conf").unwrap();
    t.env.settle().await;
    assert_eq!(start.elapsed().as_millis() / 10, 20);
    assert_eq!(t.count(method::OPEN_FILES), sessions + 1);
    assert_eq!(t.count(method::FILES_READ), 1);
    let state = document.state();
    assert_eq!((state.name.as_str(), state.dir.as_str()), ("a.conf", HOME));
    assert_eq!(state.host, t.env.app.hosts().name(t.env.connection));
    assert_eq!((state.size, state.size_text.as_str(), state.loading_text.as_str()), (4, "4 B", ""));
    assert_eq!((state.encoding.as_str(), state.line_ending.as_str()), ("UTF-8", "LF"));
    assert_eq!(state.encodings.last().unwrap(), "UTF-16BE");
    assert!(state.editable && !state.dirty && !state.partial && state.read_only.is_none());
    assert_eq!(all(&document), "a\nb\n");
    assert_eq!(document.text(state.revision, 0), None);
}

#[tokio::test]
async fn an_open_file_is_the_same_document_until_closed() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    let again = t.ask("a.conf").unwrap();
    assert!(Arc::ptr_eq(&document, &again));
    assert_ne!(t.ask("b.txt").unwrap().id(), document.id());
    document.close();
    let anew = t.ask("a.conf").unwrap();
    assert_ne!(anew.id(), document.id());
}

#[tokio::test]
async fn folders_and_special_files_are_refused() {
    let t = test("a", 0o644).await;
    let refused = |text: Text| Some(app_error(&text));
    let name = |id, name: &str| Text::new(id).arg("name", Arg::Str(name.into()));
    assert_eq!(t.ask("sub").err(), refused(Text::new("error-file-not-a-file")));
    assert_eq!(t.ask("sp").err(), refused(name("files-special", "sp")));
    assert!(!t.env.app.documents().any());
    for (link, reason) in [("ld", name("transfer-folder-link", "ld")), ("lp", name("files-special", "lp"))] {
        let document = t.ask(link).unwrap();
        loaded(&document).await;
        let message = reason.render(i18n::current_tag());
        assert_eq!(document.state().status, DocumentStatus::Failed { message });
    }
    assert_eq!(t.count(method::FILES_OPEN), 0);
    let document = t.ask("lf").unwrap();
    loaded(&document).await;
    assert_eq!(document.state().status, DocumentStatus::Ready);
}

#[tokio::test]
async fn a_large_file_arrives_in_pieces_and_a_larger_one_stops_after_the_first() {
    let t = test("a", 0o644).await;
    for (name, size) in [("log", 9 * 1024 * 1024), ("huge", LIMIT + 1)] {
        t.remote.put_file(&format!("{HOME}/{name}"), size, TIME, 0o644);
    }
    t.env.app.files().refresh(t.env.session.clone()).await.unwrap();

    let gate = t.env.mock.gate(method::FILES_READ, 3);
    let document = t.ask("log").unwrap();
    gate.entered().await;
    let state = document.state();
    assert_eq!((state.status, state.pieces, state.editable), (DocumentStatus::Loading, 2, false));
    assert_eq!(state.loading_text, "Loading 91% · 8.3 MB / 9.0 MB");
    let first = document.text(0, 0).unwrap();
    assert_eq!((first.text.len() as u64, first.done), (FIRST, false));
    assert_eq!(document.text(first.revision, 0), None);
    gate.release();
    loaded(&document).await;
    let second = document.text(first.revision, 1).unwrap();
    let third = document.text(first.revision, 2).unwrap();
    assert_eq!((second.text.len() as u64, second.done, third.done), (SEGMENT, false, true));
    assert_eq!(first.text.len() + second.text.len() + third.text.len(), 9 * 1024 * 1024);

    let document = t.ask("huge").unwrap();
    loaded(&document).await;
    let state = document.state();
    assert_eq!((state.size, state.pieces, state.partial, state.editable), (LIMIT + 1, 0, true, false));
    assert!(!document.save(1, "x".into(), true).await);
    assert_eq!(t.count(method::FILES_REPLACE), 0);
}

#[tokio::test]
async fn a_file_that_reports_no_size_is_read_to_its_end() {
    let t = test("a", 0o644).await;
    let content = "line\n".repeat(100_000);
    t.remote.put_content(CONF, content.clone(), TIME, 0o644);
    t.remote.report(CONF, 0, Some(TIME));
    let document = t.open().await;
    let state = document.state();
    assert_eq!((state.size, state.editable), (500_000, true));
    assert_eq!(all(&document), content);

    t.remote.put_content(CONF, "", TIME, 0o644);
    document.reload(None);
    loaded(&document).await;
    assert_eq!((all(&document).as_str(), document.state().size), ("", 0));
    assert!(document.save(1, String::new(), false).await);
    assert_eq!(t.written(), "");
}

#[tokio::test]
async fn a_binary_file_is_not_shown() {
    let t = test(b"\x7fELF\0\0".as_slice(), 0o644).await;
    let document = t.open().await;
    let state = document.state();
    assert_eq!(
        (state.status, state.size_text.as_str(), state.editable),
        (DocumentStatus::Binary, "Binary file · 6 B", false)
    );
    assert_eq!(document.text(0, 0), None);
}

#[tokio::test]
async fn a_save_writes_the_file_back_and_refreshes_the_panel() {
    let t = test("a\r\nb\r\n", 0o644).await;
    let document = t.open().await;
    assert_eq!((all(&document).as_str(), document.state().line_ending.as_str()), ("a\nb\n", "CRLF"));
    document.edited(1);
    assert!(document.state().dirty);
    let lists = t.count(method::FILES_LIST);
    assert!(document.save(1, "a\nb\nc\n".into(), false).await);
    assert_eq!(t.written(), "a\r\nb\r\nc\r\n");
    let state = document.state();
    assert_eq!((state.dirty, state.saving, state.problem, state.size), (false, false, None, 9));
    until("the folder is listed again", || t.count(method::FILES_LIST) > lists).await;
    assert!(document.save(2, "d\n".into(), false).await);
    assert_eq!(t.written(), "d\r\n");
}

#[tokio::test]
async fn typing_during_a_save_stays_unsaved_and_the_next_save_waits() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    document.edited(1);
    let gate = t.env.mock.gate(method::FILES_REPLACE, 1);
    let first = document.save(1, "one".into(), false);
    let second = async {
        gate.entered().await;
        assert!(document.state().saving);
        document.edited(2);
        let next = document.save(2, "two".into(), false);
        let release = async {
            tokio::task::yield_now().await;
            assert_eq!(t.count(method::FILES_REPLACE), 1);
            document.edited(3);
            gate.release();
        };
        tokio::join!(next, release).0
    };
    assert_eq!(tokio::join!(first, second), (true, true));
    assert_eq!(t.written(), "two");
    assert!(document.state().dirty);
    assert_eq!(t.env.app.documents().unsaved(), ["a.conf"]);
    assert!(document.save(3, "three".into(), false).await);
    assert!(!document.state().dirty);
}

#[tokio::test]
async fn a_file_changed_on_the_host_is_replaced_only_when_told_to() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    document.edited(1);
    t.remote.put_content(CONF, "theirs", TIME + 9, 0o644);
    let changed = Some(DocumentProblem::Changed {
        message: message("document-changed"),
    });
    assert!(!document.save(1, "mine".into(), false).await);
    let state = document.state();
    assert_eq!((state.problem, state.dirty, t.written().as_str()), (changed.clone(), true, "theirs"));
    document.dismiss();
    assert_eq!(document.state().problem, None);
    assert!(document.save(1, "mine".into(), true).await);
    assert_eq!((document.state().problem, t.written().as_str()), (None, "mine"));
    assert!(document.save(2, "again".into(), false).await);

    t.remote.put_content(CONF, "theirs", TIME + 90, 0o644);
    assert!(!document.save(3, "mine".into(), false).await);
    assert_eq!(document.state().problem, changed);
    document.reload(None);
    loaded(&document).await;
    assert_eq!((document.state().problem, all(&document).as_str()), (None, "theirs"));
    assert!(!document.state().dirty);
}

#[tokio::test]
async fn a_file_without_a_time_counts_as_changed() {
    let t = test("a", 0o644).await;
    t.remote.report(CONF, 1, None);
    let document = t.open().await;
    assert!(!document.save(1, "b".into(), false).await);
    assert!(matches!(document.state().problem, Some(DocumentProblem::Changed { .. })));
    assert_eq!(t.count(method::FILES_REPLACE), 0);
    assert!(document.save(1, "b".into(), true).await);
    assert_eq!(t.written(), "b");
}

#[tokio::test]
async fn a_file_that_cannot_be_written_is_read_only() {
    let t = test("a", 0o444).await;
    let document = t.open().await;
    let state = document.state();
    assert_eq!((state.read_only, state.editable), (Some(message("document-read-only")), false));
    assert_eq!(all(&document), "a");
    assert!(!document.save(1, "b".into(), true).await);
    assert_eq!(t.written(), "a");
}

#[tokio::test]
async fn an_encoding_that_would_change_the_file_is_read_only() {
    let content = GBK.encode("# 服务器配置，静态文件缓存三十天\n").0;
    let t = test(content.clone(), 0o644).await;
    let document = t.open().await;
    let state = document.state();
    assert_eq!((state.encoding.as_str(), state.editable), ("gb18030", true));
    assert_eq!(all(&document), "# 服务器配置，静态文件缓存三十天\n");

    document.reload(Some("UTF-8".into()));
    loaded(&document).await;
    let state = document.state();
    let reason = i18n::tf("document-read-only-encoding", &[("encoding", Arg::Str("UTF-8".into()))]);
    assert_eq!((state.encoding.as_str(), state.read_only, state.editable), ("UTF-8", Some(reason), false));
    assert!(!document.save(1, "x".into(), true).await);
    assert_eq!(t.remote.content(CONF).unwrap(), *content);
}

#[tokio::test]
async fn text_that_cannot_be_encoded_is_not_written() {
    let t = test(GBK.encode("# 服务器配置\n").0, 0o644).await;
    let document = t.open().await;
    document.reload(Some("Shift_JIS".into()));
    loaded(&document).await;
    document.reload(Some("windows-1252".into()));
    loaded(&document).await;
    assert!(document.state().editable);
    assert!(!document.save(1, "中".into(), false).await);
    let reason = Text::new("document-unencodable").arg("encoding", Arg::Str("windows-1252".into()));
    assert_eq!(document.state().problem, save_failed(reason));
    assert_eq!(t.count(method::FILES_REPLACE), 0);
}

#[tokio::test]
async fn a_failed_save_keeps_the_changes_and_can_be_repeated() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    document.edited(1);
    t.env.mock.fail_next(method::FILES_REPLACE, closed());
    assert!(!document.save(1, "b".into(), false).await);
    let state = document.state();
    assert_eq!((state.problem, state.dirty, state.saving), (save_failed(error_text(&closed())), true, false));
    assert!(document.save(1, "b".into(), false).await);
    let state = document.state();
    assert_eq!((state.problem, state.dirty, t.written().as_str()), (None, false, "b"));
}

#[tokio::test]
async fn a_load_that_breaks_off_leaves_nothing_to_edit_and_can_be_repeated() {
    let t = test("a\n".repeat(FIRST as usize), 0o644).await;
    let lost = error_text(&closed());
    let shrunk = error_text(&BackendError::File(FileError::SourceChanged));
    let document = t.open().await;
    for (cut, reason) in [(false, lost), (true, shrunk)] {
        let gate = t.env.mock.gate(method::FILES_READ, t.count(method::FILES_READ) + 2);
        document.reload(None);
        gate.entered().await;
        assert_eq!(document.state().pieces, 1);
        match cut {
            true => t.remote.put_content(CONF, "short", TIME, 0o644),
            false => t.remote.kill(),
        }
        gate.release();
        loaded(&document).await;
        let state = document.state();
        let message = reason.render(i18n::current_tag());
        assert_eq!((state.status, state.pieces, state.editable), (DocumentStatus::Failed { message }, 0, false));
        assert!(!document.save(1, "x".into(), true).await);
    }
    document.reload(None);
    loaded(&document).await;
    assert_eq!(all(&document), "short");
}

#[tokio::test]
async fn a_reload_during_a_save_does_nothing() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    document.edited(1);
    let gate = t.env.mock.gate(method::FILES_REPLACE, 1);
    let reload = async {
        assert!(document.state().saving);
        document.reload(None);
        gate.entered().await;
        document.reload(Some("GBK".into()));
        t.remote.kill();
        gate.release();
    };
    assert!(!tokio::join!(document.save(1, "b".into(), false), reload).0);
    let state = document.state();
    assert_eq!((state.status, state.dirty, state.saving), (DocumentStatus::Ready, true, false));
    assert_eq!(state.problem, save_failed(error_text(&closed())));
    assert_eq!(t.count(method::FILES_READ), 1);
    assert!(document.save(1, "b".into(), false).await);
    document.reload(None);
    loaded(&document).await;
    assert_eq!((all(&document).as_str(), document.state().dirty), ("b", false));
}

#[tokio::test]
async fn an_older_save_that_comes_late_is_not_written() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    document.edited(2);
    let saves = tokio::join!(document.save(2, "new".into(), false), document.save(1, "old".into(), false));
    assert_eq!(saves, (true, true));
    assert_eq!((t.count(method::FILES_REPLACE), t.written().as_str()), (1, "new"));
    assert!(!document.state().dirty);
}

#[tokio::test]
async fn a_closed_document_only_finishes_the_write_that_runs() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    let gate = t.env.mock.gate(method::FILES_REPLACE, 1);
    let close = async {
        gate.entered().await;
        document.close();
        gate.release();
    };
    let saves = tokio::join!(document.save(1, "b".into(), false), document.save(2, "c".into(), false), close);
    assert_eq!((saves.0, saves.1), (true, false));
    assert!(!document.save(3, "d".into(), true).await);
    document.reload(None);
    t.env.settle().await;
    assert_eq!((t.count(method::FILES_READ), t.written().as_str()), (1, "b"));
}

#[tokio::test]
async fn a_file_deleted_on_the_host_counts_as_changed() {
    let t = test("a", 0o600).await;
    let document = t.open().await;
    t.remote.remove(CONF);
    assert!(!document.save(1, "b".into(), false).await);
    assert!(matches!(document.state().problem, Some(DocumentProblem::Changed { .. })));
    assert!(document.save(1, "b".into(), true).await);
    assert_eq!(t.written(), "b");
}

#[tokio::test]
async fn a_reload_looks_at_the_file_before_it_opens_it() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    let opened = t.count(method::FILES_OPEN);
    t.remote.put_other(CONF);
    document.reload(None);
    loaded(&document).await;
    let message = i18n::tf("files-special", &[("name", Arg::Str("a.conf".into()))]);
    assert_eq!(document.state().status, DocumentStatus::Failed { message });
    assert_eq!(t.count(method::FILES_OPEN), opened);
}

#[tokio::test(start_paused = true)]
async fn a_reload_or_a_close_ends_the_load_before_it() {
    let t = test("a", 0o644).await;
    t.remote.delay(Duration::from_secs(1));
    let document = t.ask("a.conf").unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let counts = || (t.count(method::FILES_OPEN), t.count(method::FILES_STAT));
    let (opens, stats) = counts();
    document.reload(None);
    document.reload(None);
    tokio::time::sleep(Duration::from_millis(500)).await;
    document.close();
    t.env.settle().await;
    assert_eq!(counts(), (opens, stats + 1));
}

#[tokio::test(start_paused = true)]
async fn a_large_save_tells_how_far_it_is() {
    let t = test("a", 0o644).await;
    let document = t.open().await;
    for (size, shown) in [(SEGMENT, ""), (SEGMENT + 1, "Saving 0% · 0 B / 8.0 MB")] {
        let gate = t.env.mock.gate(method::FILES_REPLACE, t.count(method::FILES_REPLACE) + 1);
        let look = async {
            gate.entered().await;
            let told = || t.env.rec.changed().iter().filter(|model| **model == ModelId::Documents).count();
            let before = told();
            tokio::time::sleep(Duration::from_millis(1100)).await;
            assert_eq!(told() - before, if shown.is_empty() { 0 } else { 4 });
            let state = document.state();
            assert_eq!((state.saving, state.saving_text.as_str()), (true, shown));
            gate.release();
        };
        let text = "a".repeat(size as usize);
        assert!(tokio::join!(document.save(size, text, true), look).0);
        assert_eq!(document.state().saving_text, "");
    }
}

#[tokio::test]
async fn a_file_larger_than_listed_is_judged_by_enough_of_it() {
    let emoji = "😀".encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
    let long = |bytes: &[u8]| bytes.repeat(LIMIT as usize / bytes.len() + 1);
    let (large, wide) = (long(b"line\n"), [b"\xFE\xFF".to_vec(), long(&emoji)].concat());
    for (listed, content, start) in [("a", large, "line\n"), ("abc", wide, "😀😀")] {
        let t = test(listed, 0o644).await;
        t.remote.put_content(CONF, content, TIME, 0o644);
        let document = t.open().await;
        assert!(document.state().partial);
        let part = document.part(PartAt::From { offset: 0 }).await.unwrap();
        assert!(part.text.starts_with(start) && part.text.len() > 200_000);
    }
    let t = test("ab", 0o644).await;
    t.remote.put_content(CONF, b"ab\0\0\0\0".to_vec(), TIME, 0o644);
    assert_eq!(t.open().await.state().status, DocumentStatus::Binary);
}

#[tokio::test]
async fn the_language_is_known_with_the_first_text() {
    let t = test("server {}\n", 0o644).await;
    let document = t.open().await;
    assert_eq!(document.state().language, "INI");
    assert_eq!(document.syntax(false).unwrap().start(9).line, 0);
    let document = t.ask("b.txt").unwrap();
    loaded(&document).await;
    assert_eq!(document.state().language, message("document-plain"));
    assert!(document.syntax(true).is_none());
}

#[tokio::test]
async fn a_locked_app_shows_nothing_of_a_document() {
    let t = test("a", 0o444).await;
    let document = t.open().await;
    document.edited(1);
    t.env.app.set_password(None, "open sesame".into()).await.unwrap();
    let before = t.env.rec.changed().len();
    t.env.app.lock().await;
    assert!(t.env.rec.changed()[before..].contains(&ModelId::Documents));
    let state = document.state();
    for text in [&state.name, &state.host, &state.dir, &state.size_text] {
        assert_eq!(text, "");
    }
    assert_eq!((state.read_only, state.dirty), (Some(String::new()), true));
    assert_eq!(document.text(0, 0), None);
    assert!(t.ask("a.conf").is_err());
    let before = t.env.rec.changed().len();
    t.env.app.unlock("open sesame".into()).await;
    assert!(t.env.rec.changed()[before..].contains(&ModelId::Documents));
    assert_eq!((document.state().name.as_str(), all(&document).as_str()), ("a.conf", "a"));
}
