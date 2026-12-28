//! Remote text files opened in the built-in editor. The text lives in the view. Here are its
//! pieces until the view has taken them, and what is needed to write it back unharmed.
//!
//! A file keeps the route of the panel it was opened from. A reload or a close ends the load before
//! it, and the ticket keeps out what that load still had to say. The state stays `Loading` until
//! everything is read and judged, so that nothing is edited half-loaded.
//! Saves run one at a time, and one older than what is already saved is not written. A reload does
//! nothing while a save runs or waits, as it would throw away what a failed save leaves unsaved.
//! After a close only the write that already runs goes on.
//! A save without a known size and time counts as a conflict until it is confirmed.
//! `writable` runs before `open` on Windows, where a file open for writing cannot be read.
//! A file over `LIMIT` is not loaded but shown in parts, see `parts`, and has no pieces.
//! Opening a pipe can hold up the whole session, so look at the target of a link and at a file that
//! is loaded again first. The first open of a file trusts the kind in the listing.
//! The listed size is what the first read asks for, as asking for more costs a round trip. If the
//! file has grown since, the rest of the first piece is read before it is judged.
//! shortcut: another program that writes as many bytes right after a save is taken for the save,
//! return the version from `replace_file` if that happens.

mod encoding;
mod goto;
mod parts;
mod syntax;

use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{BResult, BackendError, FileReader, FilesLink};
use crate::errors::error_text;
use crate::files::{Files, FilesPlace, Picked, Place, is_folder};
use crate::format;
use crate::hosts::Hosts;
use crate::i18n::{self, Arg, Text};
use crate::prompts::plain;
use encoding::{Endings, Format, Reading};
use encoding_rs::Encoding;
pub use goto::document_row;
pub use parts::{DocumentPart, FoundText, PartAt};
use rokan_core::connections::ENCODINGS;
use rokan_core::ssh::{FileError, Kind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use syntax::Grammar;
pub use syntax::{Syntax, SyntaxSpan, SyntaxStart};
use tokio::task::AbortHandle;

const LIMIT: u64 = 100 * 1024 * 1024;
const FIRST: u64 = 256 * 1024;
const SEGMENT: u64 = 8 * 1024 * 1024;
const SHOWN: usize = 4096;
const TICK: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DocumentText {
    pub revision: u64,
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DocumentStatus {
    Loading,
    Ready,
    Binary,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DocumentProblem {
    Changed { message: String },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DocumentState {
    pub name: String,
    pub host: String,
    pub dir: String,
    pub status: DocumentStatus,
    pub size: u64,
    pub size_text: String,
    pub loading_text: String,
    pub saving_text: String,
    pub revision: u64,
    pub pieces: u32,
    pub partial: bool,
    pub read_only: Option<String>,
    pub editable: bool,
    pub dirty: bool,
    pub saving: bool,
    pub problem: Option<DocumentProblem>,
    pub encoding: String,
    pub encodings: Vec<String>,
    pub line_ending: String,
    pub language: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Documents {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    files: Arc<Files>,
    open: Arc<Mutex<Open>>,
}

#[derive(Default)]
struct Open {
    serial: u64,
    edits: u64,
    documents: Vec<Arc<Document>>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Document {
    inner: Arc<Inner>,
}

struct Inner {
    id: u64,
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    files: Arc<Files>,
    open: Weak<Mutex<Open>>,
    place: Place,
    file: Picked,
    turn: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    ticket: u64,
    load: Option<AbortHandle>,
    searching: Option<AbortHandle>,
    counting: Option<AbortHandle>,
    closed: bool,
    status: Status,
    chosen: Option<&'static Encoding>,
    size: u64,
    loaded: u64,
    base: Option<(u64, u64)>,
    format: Option<Format>,
    revision: u64,
    pieces: Vec<Option<String>>,
    partial: bool,
    head: Vec<u8>,
    reader: Option<Arc<dyn FileReader>>,
    known: Option<(u64, u64)>,
    grammar: Option<Grammar>,
    read_only: Option<Text>,
    change: u64,
    saved: u64,
    saves: u32,
    sending: Option<(Arc<AtomicU64>, u64)>,
    problem: Option<Problem>,
}

struct Saving(Arc<Inner>);

impl Drop for Saving {
    fn drop(&mut self) {
        self.0.lock().saves -= 1;
        self.0.core.notify(ModelId::Documents);
    }
}

#[derive(Default)]
enum Status {
    #[default]
    Loading,
    Ready,
    Binary,
    Failed(Text),
}

#[derive(Clone)]
enum Problem {
    Changed,
    Failed(Text),
}

impl Documents {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, files: Arc<Files>) -> Documents {
        Documents {
            core,
            hosts,
            files,
            open: Arc::default(),
        }
    }

    pub(crate) fn any(&self) -> bool {
        !self.open.lock().unwrap().documents.is_empty()
    }

    // Grows with every edit, so that a consent given before can be told to be outdated.
    pub(crate) fn edits(&self) -> u64 {
        self.open.lock().unwrap().edits
    }

    pub(crate) fn redraw(&self) {
        if self.any() {
            self.core.notify(ModelId::Documents);
        }
    }

    pub(crate) fn unsaved(&self) -> Vec<String> {
        let open = self.open.lock().unwrap();
        let dirty = open.documents.iter().filter(|document| document.inner.lock().dirty());
        dirty.map(|document| plain(&document.inner.file.name, SHOWN)).collect()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Documents {
    pub fn open(&self, place: FilesPlace, row: String) -> Result<Arc<Document>, AppError> {
        self.core.admit_unlocked()?;
        let (place, file) = self.files.picked(&place, &row)?;
        if file.kind != Kind::Symlink {
            file.check(file.kind).map_err(|text| app_error(&text))?;
        }
        let document = {
            let mut open = self.open.lock().unwrap();
            let same = |document: &&Arc<Document>| {
                let at = &document.inner;
                (at.place.connection, &at.place.route, &at.file.path) == (place.connection, &place.route, &file.path)
            };
            if let Some(document) = open.documents.iter().find(same) {
                return Ok(document.clone());
            }
            open.serial += 1;
            let document = Arc::new(Document {
                inner: Arc::new(Inner {
                    id: open.serial,
                    core: self.core.clone(),
                    hosts: self.hosts.clone(),
                    files: self.files.clone(),
                    open: Arc::downgrade(&self.open),
                    place,
                    file,
                    turn: tokio::sync::Mutex::default(),
                    state: Mutex::default(),
                }),
            });
            open.documents.push(document.clone());
            document
        };
        document.reload(None);
        Ok(document)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Document {
    pub fn id(&self) -> u64 {
        self.inner.id
    }

    pub fn state(&self) -> DocumentState {
        self.inner.core.snapshot(
            || self.inner.view(),
            |state| {
                for text in [
                    &mut state.name,
                    &mut state.host,
                    &mut state.dir,
                    &mut state.size_text,
                    &mut state.loading_text,
                    &mut state.saving_text,
                ] {
                    text.clear();
                }
                state.read_only.iter_mut().for_each(String::clear);
                if let DocumentStatus::Failed { message } = &mut state.status {
                    message.clear();
                }
                if let Some(DocumentProblem::Changed { message } | DocumentProblem::Failed { message }) = &mut state.problem {
                    message.clear();
                }
            },
        )
    }

    pub fn text(&self, revision: u64, pieces: u32) -> Option<DocumentText> {
        let mut state = self.inner.lock();
        let take = || {
            let at = if revision == state.revision { pieces as usize } else { 0 };
            Some(DocumentText {
                text: state.pieces.get_mut(at)?.take()?,
                revision: state.revision,
                done: at + 1 == state.pieces.len() && matches!(state.status, Status::Ready),
            })
        };
        self.inner.core.while_unlocked(take).flatten()
    }

    pub fn syntax(&self, utf16: bool) -> Option<Arc<Syntax>> {
        let state = self.inner.lock();
        state.grammar.map(|grammar| Arc::new(Syntax::new(grammar, utf16, state.size)))
    }

    pub fn edited(&self, change: u64) {
        let (more, flipped) = {
            let mut state = self.inner.lock();
            let (before, dirty) = (state.change, state.dirty());
            state.change = before.max(change);
            (state.change > before, state.dirty() != dirty)
        };
        if let Some(open) = self.inner.open.upgrade().filter(|_| more) {
            open.lock().unwrap().edits += 1;
        }
        if flipped {
            self.inner.core.notify(ModelId::Documents);
        }
    }

    pub async fn save(&self, change: u64, text: String, overwrite: bool) -> bool {
        let inner = self.inner.clone();
        let saving = {
            let mut state = inner.lock();
            if !state.editable() {
                return false;
            }
            state.problem = None;
            state.saves += 1;
            Saving(inner.clone())
        };
        self.edited(change);
        inner.core.notify(ModelId::Documents);
        let working = inner.core.busy.start();
        let save = async move {
            let (_working, _saving) = (working, saving);
            Ok(inner.save(change, text, overwrite).await)
        };
        self.inner.core.exec(save).await.unwrap_or(false)
    }

    pub fn reload(&self, encoding: Option<String>) {
        {
            let mut state = self.inner.lock();
            if state.saves > 0 || state.closed {
                return;
            }
            state.stop();
            let (inner, ticket) = (self.inner.clone(), state.ticket);
            let load = self.inner.core.spawn(async move {
                if let Err(fault) = inner.load(ticket).await {
                    inner.update(ticket, |state| state.fail(fault));
                }
            });
            *state = State {
                ticket,
                load: Some(load.abort_handle()),
                revision: state.revision + 1,
                chosen: encoding.and_then(|name| Encoding::for_label(name.as_bytes())).or(state.chosen),
                ..State::default()
            };
        }
        self.inner.core.notify(ModelId::Documents);
    }

    pub fn dismiss(&self) {
        self.inner.lock().problem = None;
        self.inner.core.notify(ModelId::Documents);
    }

    pub fn close(&self) {
        {
            let mut state = self.inner.lock();
            state.stop();
            state.closed = true;
            (state.head, state.reader) = (Vec::new(), None);
        }
        if let Some(open) = self.inner.open.upgrade() {
            open.lock().unwrap().documents.retain(|document| document.inner.id != self.inner.id);
        }
        self.inner.core.notify(ModelId::Documents);
    }
}

impl Picked {
    fn check(&self, target: Kind) -> Result<(), Text> {
        match is_folder(self.kind, target, &self.name)? {
            true => Err(error_text(&BackendError::File(FileError::NotAFile))),
            false => Ok(()),
        }
    }
}

impl State {
    fn stop(&mut self) {
        self.ticket += 1;
        for task in [&mut self.load, &mut self.searching, &mut self.counting] {
            if let Some(task) = task.take() {
                task.abort();
            }
        }
    }

    fn fail(&mut self, fault: Text) {
        self.pieces.clear();
        self.revision += 1;
        self.status = Status::Failed(fault);
        (self.partial, self.head, self.reader) = (false, Vec::new(), None);
    }

    fn dirty(&self) -> bool {
        self.change != self.saved
    }

    fn editable(&self) -> bool {
        matches!(self.status, Status::Ready) && self.read_only.is_none() && !self.partial && !self.closed
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn update(&self, ticket: u64, change: impl FnOnce(&mut State)) -> bool {
        {
            let mut state = self.lock();
            if state.ticket != ticket {
                return false;
            }
            change(&mut state);
        }
        self.core.notify(ModelId::Documents);
        true
    }

    fn view(&self) -> DocumentState {
        let host = self.hosts.name(self.place.connection);
        let lang = i18n::current_tag();
        let state = self.lock();
        let size = || Arg::Str(format::bytes(state.size));
        let percent = |done: u64, all: u64| Arg::Str((done * 100 / all).to_string());
        DocumentState {
            name: plain(&self.file.name, SHOWN),
            host,
            dir: plain(&self.place.dir, SHOWN),
            status: match &state.status {
                Status::Loading => DocumentStatus::Loading,
                Status::Ready => DocumentStatus::Ready,
                Status::Binary => DocumentStatus::Binary,
                Status::Failed(fault) => DocumentStatus::Failed { message: fault.render(lang) },
            },
            size: state.size,
            size_text: match state.status {
                Status::Binary => Text::new("document-binary-size").arg("size", size()).render(lang),
                _ => format::bytes(state.size),
            },
            loading_text: match state.status {
                Status::Loading if state.size > 0 => Text::new("document-loading")
                    .arg("percent", percent(state.loaded, state.size))
                    .arg("loaded", Arg::Str(format::bytes(state.loaded)))
                    .arg("size", size())
                    .render(lang),
                _ => String::new(),
            },
            saving_text: state.sending.as_ref().map_or_else(String::new, |(sent, size)| {
                let sent = sent.load(Ordering::SeqCst);
                Text::new("document-saving")
                    .arg("percent", percent(sent, *size))
                    .arg("sent", Arg::Str(format::bytes(sent)))
                    .arg("size", Arg::Str(format::bytes(*size)))
                    .render(lang)
            }),
            revision: state.revision,
            pieces: state.pieces.len() as u32,
            partial: state.partial,
            read_only: state.read_only.as_ref().map(|reason| reason.render(lang)),
            editable: state.editable(),
            dirty: state.dirty(),
            saving: state.saves > 0,
            problem: state.problem.as_ref().map(|problem| match problem {
                Problem::Changed => DocumentProblem::Changed {
                    message: Text::new("document-changed").render(lang),
                },
                Problem::Failed(reason) => DocumentProblem::Failed {
                    message: Text::new("document-save-failed").arg("reason", Arg::Str(reason.render(lang))).render(lang),
                },
            }),
            encoding: state.format.map(|format| format.encoding.name().to_owned()).unwrap_or_default(),
            encodings: ENCODINGS.iter().chain(&["UTF-16LE", "UTF-16BE"]).map(|&name| name.to_owned()).collect(),
            line_ending: match state.format.map(|format| format.endings) {
                None => String::new(),
                Some(Endings::Lf) => "LF".to_owned(),
                Some(Endings::Crlf) => "CRLF".to_owned(),
                Some(Endings::Mixed) => Text::new("document-mixed").render(lang),
            },
            language: match state.grammar {
                Some(grammar) => grammar.name.clone(),
                None => Text::new("document-plain").render(lang),
            },
        }
    }

    async fn link(&self) -> BResult<Arc<dyn FilesLink>> {
        self.core.backend.open_files(self.place.connection, true, Some(self.place.route.clone())).await
    }

    async fn load(&self, ticket: u64) -> Result<(), Text> {
        tokio::task::spawn_blocking(syntax::grammars);
        let fault = |error: BackendError| error_text(&error);
        let (link, path) = (self.link().await.map_err(fault)?, &self.file.path);
        let mut listed = self.file.size;
        if self.file.kind == Kind::Symlink || ticket > 1 {
            let now = link.stat(path.clone()).await.map_err(fault)?;
            self.file.check(now.kind)?;
            listed = now.size;
        }
        let first = listed.filter(|&size| size > 0).map_or(FIRST, |size| size.min(FIRST));
        let (writable, reader) = if link.windows() {
            (link.writable(path.clone()).await.map_err(fault)?, link.open(path.clone()).await.map_err(fault)?)
        } else {
            tokio::try_join!(link.writable(path.clone()), link.open(path.clone())).map_err(fault)?
        };
        let (meta, mut bytes) = tokio::try_join!(reader.meta(), reader.read(0..first)).map_err(fault)?;
        self.file.check(meta.kind)?;
        let size = meta.size.unwrap_or(0);
        let end = if size == 0 { LIMIT } else { size };
        let start = end.min(FIRST);
        if first < start && bytes.len() as u64 == first {
            bytes.extend(reader.read(first..start).await.map_err(fault)?);
        }
        bytes.truncate(start as usize);
        let mut reading = Reading::new(self.lock().chosen);
        let (mut at, mut want) = (0, start);
        let mut head = if size > LIMIT { bytes.clone() } else { Vec::new() };
        let (piece, partial) = loop {
            let short = (bytes.len() as u64) < want;
            if short && size > 0 {
                return Err(fault(BackendError::File(FileError::SourceChanged)));
            }
            at += bytes.len() as u64;
            let partial = size > LIMIT || size == 0 && at == LIMIT;
            let whole = !partial && (short || at == size);
            let named = (at == bytes.len() as u64).then(|| path.clone());
            let (piece, grammar);
            (reading, piece, grammar) = blocking(move || {
                let piece = reading.push(bytes, whole);
                let first_line = piece.as_deref().and_then(|piece| piece.lines().next()).unwrap_or_default();
                let grammar = named.map(|path| syntax::recognize(&path, first_line));
                (reading, piece, grammar)
            })
            .await?;
            if let Some(grammar) = grammar {
                let mut state = self.lock();
                if state.ticket == ticket {
                    state.grammar = grammar;
                }
            }
            let Some(piece) = piece else {
                self.update(ticket, |state| {
                    (state.size, state.status) = (size.max(at), Status::Binary);
                    state.pieces.clear();
                });
                break (None, false);
            };
            if whole || partial {
                break (Some(piece), partial);
            }
            let format = reading.format();
            let going = self.update(ticket, |state| {
                (state.size, state.loaded, state.format) = (size, at, format);
                state.pieces.push(Some(piece));
            });
            if !going {
                return Ok(());
            }
            want = SEGMENT.min(end - at);
            bytes = reader.read(at..at + want).await.map_err(fault)?;
        };
        let Some(piece) = piece else { return Ok(()) };
        let (format, again) = blocking(move || reading.finish(!partial)).await?;
        let read_only = if !writable {
            Some(Text::new("document-read-only"))
        } else if !format.exact {
            Some(Text::new("document-read-only-encoding").arg("encoding", Arg::Str(format.encoding.name().to_owned())))
        } else {
            None
        };
        let done = self.update(ticket, |state| {
            match again {
                _ if partial => {
                    state.revision += 1;
                    state.pieces.clear();
                    (state.head, state.reader) = (std::mem::take(&mut head), Some(reader));
                }
                Some(pieces) => {
                    state.revision += 1;
                    state.pieces = pieces.into_iter().map(Some).collect();
                }
                None => state.pieces.push(Some(piece)),
            }
            (state.size, state.loaded, state.base) = (size.max(at), at, meta.size.zip(meta.modified));
            (state.format, state.partial, state.read_only) = (Some(format), partial, read_only);
            state.status = Status::Ready;
        });
        if done {
            self.files.used(self.place.connection, vec![(false, path.clone())]);
        }
        Ok(())
    }

    async fn save(&self, change: u64, text: String, overwrite: bool) -> bool {
        let _turn = self.turn.lock().await;
        let (format, base) = {
            let state = self.lock();
            if change < state.saved {
                return true;
            }
            let Some(format) = state.format.filter(|_| !state.closed) else { return false };
            (format, state.base)
        };
        let written = self.write(text, format, base, overwrite).await;
        let saved = written.is_ok();
        {
            let mut state = self.lock();
            state.sending = None;
            match written {
                Ok((size, base)) => (state.size, state.base, state.saved, state.problem) = (size, base, change, None),
                Err(problem) => state.problem = Some(problem),
            }
        }
        if saved {
            self.files.changed(self.place.connection, &self.place.dir);
        }
        saved
    }

    async fn write(&self, text: String, format: Format, base: Option<(u64, u64)>, overwrite: bool) -> Result<(u64, Option<(u64, u64)>), Problem> {
        let failed = |error| match error {
            BackendError::File(FileError::Exists) => Problem::Changed,
            error => Problem::Failed(error_text(&error)),
        };
        let bytes = blocking(move || format.encode(&text)).await.map_err(Problem::Failed)?;
        let Some(bytes) = bytes else {
            let name = Arg::Str(format.encoding.name().to_owned());
            return Err(Problem::Failed(Text::new("document-unencodable").arg("encoding", name)));
        };
        let expect = base.filter(|_| !overwrite);
        if expect.is_none() && !overwrite {
            return Err(Problem::Changed);
        }
        let size = bytes.len() as u64;
        let link = self.link().await.map_err(failed)?;
        let sent = Arc::new(AtomicU64::new(0));
        let large = size > SEGMENT;
        if large {
            self.lock().sending = Some((sent.clone(), size));
            self.core.notify(ModelId::Documents);
        }
        let mut replace = link.replace(self.file.path.clone(), bytes, expect, sent);
        let base = loop {
            tokio::select! {
                base = &mut replace => break base.map_err(failed)?,
                () = tokio::time::sleep(TICK), if large => self.core.notify(ModelId::Documents),
            }
        };
        Ok((size, base))
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Text> {
    tokio::task::spawn_blocking(work).await.map_err(|_| error_text(&BackendError::Unavailable))
}

#[cfg(test)]
mod tests;
