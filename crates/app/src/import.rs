//! Connection import shared by onboarding and the import dialog. Source files can contain
//! credentials. Require an unlocked app and discard stale probes and reads by generation.
//! Keep passphrases zeroizing and expose only their presence.
//!
//! Rows use record indices, keys use preview positions. Allow at most one overwrite per
//! existing connection. Check group key coverage at the deepest existing ancestor. An
//! overwrite without an incoming path keeps its group when preserving source groups.
//! The commit checks that coverage itself. One that nobody agreed to writes nothing and keeps the preview and passphrases.
//! Bind choices to the preview's versions and key identities. Never retry a stale commit
//! automatically. Retain actions only for unchanged origins and duplicate targets.
//! Carry key picks and passphrases forward only for identical nonempty paths and key state.
//! Showing another source or path discards the preview, so a preview always belongs to `kind` and `path`. A new form
//! waits for the work of the previous one.
//!
//! Count the commit as busy before publishing it. Closing cannot cancel its writes. Locking
//! invalidates the result. Only the latest claim's guard may clear the flow on shutdown or
//! a changed lock generation, even if an earlier commit is still refreshing hosts.
//!
//! shortcut: the commit is a single backend call without progress, so the view shows indeterminate
//! progress; add a progress callback to the core commit when a progress bar is needed.

use crate::ai::{MoveApproval, approved};
use crate::app::{AppError, Core, ModelId, app_error, failed, locked};
use crate::backend::{BResult, BackendError, ImportSource, SourceKind, SourceProbe};
use crate::editor::Choice;
use crate::errors::{error_text, incomplete_text, problem_name};
use crate::hosts::{Hosts, group_paths};
use crate::i18n::{self, Arg, Text};
use crate::sessions::ConfirmText;
use rokan_core::connections::{ConnectionError, ConnectionProfile, ProxyConfig};
use rokan_core::import::{
    Action, AuthPreview, Batch, Change, Duplicate, ImportChoices, ImportFailure, ImportGroup, ImportPreview, ImportReport, Incomplete, KeyChoice, KeyPreview,
    KeyState, Origin, PreviewItem, RejectedChoice, SkipReason, Source,
};
use rokan_core::ssh::ProxyKind;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;
use zeroize::Zeroizing;

type GroupPath = (Vec<String>, Option<Uuid>);

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportApproval {
    pub text: ConfirmText,
    pub approval: Arc<MoveApproval>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportSnapshot {
    pub form: u64,
    pub step: ImportStep,
    pub committing: bool,
    pub sources: Vec<SourceOption>,
    pub kind: SourceKind,
    pub path: Option<String>,
    pub rows: Vec<ImportRow>,
    pub keys: Vec<ImportKeyRow>,
    pub skipped: Vec<SkippedRow>,
    pub sections: Vec<ImportSection>,
    pub summary: ImportSummary,
    pub groups: Vec<Choice>,
    pub notice: Option<String>,
    pub report: Option<ReportView>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ImportTarget {
    Keep,
    Existing { id: String },
    New { name: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ImportStep {
    Choose,
    Reading,
    Preview,
    Committing,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SourceOption {
    pub kind: SourceKind,
    pub path: Option<String>,
    pub available: bool,
    pub count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportRow {
    pub index: u32,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub notes: String,
    pub auth: String,
    pub jump: Vec<String>,
    pub proxy: Option<String>,
    pub proxy_password: bool,
    pub origin: String,
    pub status: String,
    pub action: RowAction,
    pub selectable: bool,
    pub details: Vec<String>,
    pub help: String,
    pub blocked_by: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RowAction {
    Skip,
    Create,
    Overwrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportKeyRow {
    pub index: u32,
    pub path: Option<String>,
    pub vault_key: Option<String>,
    pub state: String,
    pub encrypted: bool,
    pub import: bool,
    pub passphrase_set: bool,
    pub usable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SkippedRow {
    pub name: String,
    pub origin: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportSection {
    pub group: String,
    pub rows: Vec<u32>,
    pub skipped: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportSummary {
    pub counts: Vec<String>,
    pub selection: String,
    pub selected: u32,
    pub ready: u32,
    pub duplicates: Option<DuplicateMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DuplicateMode {
    Skip,
    Overwrite,
    Mixed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ReportView {
    pub created: u32,
    pub overwritten: u32,
    pub keys: u32,
    pub password_failed: Vec<ReportEntry>,
    pub warnings: Vec<ReportEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ReportEntry {
    pub id: String,
    pub name: String,
    pub reason: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Import {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    state: Mutex<State>,
    idle: tokio::sync::Notify,
}

struct State {
    step: ImportStep,
    generation: u64,
    claims: u64,
    commits: usize,
    reads: usize,
    listing: u64,
    closing: Option<u64>,
    sources: Vec<SourceProbe>,
    chosen: Option<SourceKind>,
    picked: HashMap<SourceKind, PathBuf>,
    loaded: Option<Loaded>,
    notice: Option<Text>,
    report: Option<Report>,
    error: Option<Text>,
}

struct Loaded {
    batch: Arc<Batch>,
    preview: ImportPreview,
    groups: Vec<Choice>,
    actions: Vec<RowAction>,
    keys: Vec<KeyPick>,
}

struct KeyPick {
    import: bool,
    passphrase: Option<Zeroizing<String>>,
}

struct Report {
    created: u32,
    overwritten: u32,
    keys: u32,
    password_failed: Vec<Entry>,
    warnings: Vec<Entry>,
}

struct Entry {
    id: Uuid,
    name: String,
    reason: Reason,
}

enum Reason {
    PasswordFailed,
    Warnings(Vec<Incomplete>),
    Unavailable,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Import {
    pub fn state(&self) -> ImportSnapshot {
        let lang = i18n::current();
        self.inner.lock().snapshot(&lang)
    }

    pub async fn begin(&self) -> Result<(), AppError> {
        self.inner.until(|state| !state.occupied()).await;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.begin().await }).await
    }

    pub fn begin_read(&self, kind: SourceKind, path: Option<String>) -> Result<Option<Arc<ImportRequest>>, AppError> {
        self.inner.begin_read(kind, path)
    }

    pub fn busy(&self) -> bool {
        self.inner.lock().busy()
    }

    pub async fn settled(&self) {
        self.inner.until(|state| !state.busy()).await
    }

    pub fn set_selected(&self, index: u32, on: bool) -> Result<(), AppError> {
        self.inner.update(|loaded| {
            let mut items = loaded.preview.items.iter();
            let item = items.find(|item| u32::try_from(item.index) == Ok(index) && offered(item) != RowAction::Skip);
            let item = item.ok_or_else(|| app_error(&Text::new("import-row-action-invalid")))?;
            let (index, same) = (item.index, target(item));
            let replaced = on && same.is_some() && loaded.choose(false, |item| item.index != index && target(item) == same);
            Ok(loaded.choose(on, |item| item.index == index) || replaced)
        })
    }

    pub fn select_all(&self, on: bool) {
        let _ = self.inner.update(|loaded| Ok(loaded.choose(on, |_| true)));
    }

    pub fn overwrite_duplicates(&self, on: bool) {
        let _ = self.inner.update(|loaded| Ok(loaded.choose(on, |item| target(item).is_some())));
    }

    pub fn set_key_import(&self, index: u32, import: bool) -> Result<(), AppError> {
        self.inner.update(|loaded| {
            let pick = loaded.pick(index, |key| tickable(&key.path, &key.state))?;
            let cleared = !import && pick.passphrase.take().is_some();
            Ok(std::mem::replace(&mut pick.import, import) != import || cleared)
        })
    }

    pub fn set_passphrase(&self, index: u32, passphrase: Option<String>) -> Result<(), AppError> {
        let passphrase = passphrase.map(Zeroizing::new);
        self.inner.update(|loaded| {
            let pick = loaded.pick(index, |key| {
                tickable(&key.path, &key.state) && matches!(key.state, KeyState::Importable { encrypted: true, .. })
            })?;
            let changed = pick.passphrase.is_some() != passphrase.is_some();
            pick.passphrase = passphrase;
            Ok(changed)
        })
    }

    pub async fn approval(&self, target: ImportTarget) -> Result<Option<ImportApproval>, AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.approval(target).await }).await
    }

    pub fn begin_commit(&self, target: ImportTarget, approval: Option<Arc<MoveApproval>>) -> Result<Arc<ImportRequest>, AppError> {
        self.inner.begin_commit(target, approval)
    }

    pub async fn finish_commit(&self, ticket: Arc<ImportRequest>) -> Result<(), AppError> {
        ticket.finish().await
    }

    pub fn dismiss(&self, form: u64) {
        let mut state = self.inner.lock();
        if state.listing != form {
            return;
        }
        if state.occupied() {
            state.closing = Some(state.generation);
        } else {
            self.inner.close(state);
        }
    }

    pub fn close(&self, form: u64) -> bool {
        let state = self.inner.lock();
        if state.listing != form || state.occupied() {
            return false;
        }
        self.inner.close(state);
        true
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ImportRequest(Mutex<Option<tokio::task::JoinHandle<Result<(), AppError>>>>);

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ImportRequest {
    pub async fn finish(&self) -> Result<(), AppError> {
        let task = self.0.lock().unwrap().take().ok_or_else(|| failed(&BackendError::Unavailable))?;
        task.await.map_err(|_| failed(&BackendError::Unavailable))?
    }
}

impl Import {
    pub async fn read(&self, kind: SourceKind, path: Option<String>) -> Result<(), AppError> {
        match self.begin_read(kind, path)? {
            Some(request) => request.finish().await,
            None => Ok(()),
        }
    }

    pub async fn commit(&self, target: ImportTarget, approval: Option<Arc<MoveApproval>>) -> Result<(), AppError> {
        self.finish_commit(self.begin_commit(target, approval)?).await
    }

    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>) -> Import {
        let state = State {
            step: ImportStep::Choose,
            generation: 0,
            claims: 0,
            commits: 0,
            reads: 0,
            listing: 0,
            closing: None,
            sources: Vec::new(),
            chosen: None,
            picked: HashMap::new(),
            loaded: None,
            notice: None,
            report: None,
            error: None,
        };
        Import {
            inner: Arc::new(Inner {
                core,
                hosts,
                state: Mutex::new(state),
                idle: Default::default(),
            }),
        }
    }

    pub(crate) fn forget(&self) {
        let mut state = self.inner.lock();
        if state.step == ImportStep::Committing {
            state.generation += 1;
        } else {
            self.inner.close(state);
        }
    }

    pub(crate) fn shutdown(&self) {
        let state = self.inner.lock();
        if state.step != ImportStep::Committing {
            self.inner.close(state);
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    async fn until(&self, ready: impl Fn(&State) -> bool) {
        loop {
            let idle = self.idle.notified();
            if ready(&self.lock()) {
                return;
            }
            idle.await;
        }
    }

    fn close(&self, mut state: MutexGuard<'_, State>) {
        let changed = state.step != ImportStep::Choose || state.error.is_some();
        state.close();
        drop(state);
        if changed {
            self.core.notify_only(ModelId::Import);
        }
    }

    fn claim<T>(&self, claim: impl FnOnce(&mut State) -> Result<T, AppError>) -> Result<T, AppError> {
        let claimed = claim(&mut self.lock())?;
        self.core.notify_only(ModelId::Import);
        Ok(claimed)
    }

    fn update(&self, edit: impl FnOnce(&mut Loaded) -> Result<bool, AppError>) -> Result<(), AppError> {
        let mut state = self.lock();
        let State { step, loaded, .. } = &mut *state;
        let loaded = loaded
            .as_mut()
            .filter(|_| *step == ImportStep::Preview)
            .ok_or_else(|| failed(&BackendError::Unavailable))?;
        let changed = edit(loaded)?;
        drop(state);
        if changed {
            self.core.notify_only(ModelId::Import);
        }
        Ok(())
    }

    fn complete(&self, generation: u64, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        if state.generation != generation {
            return;
        }
        change(&mut state);
        drop(state);
        self.core.notify_only(ModelId::Import);
    }

    async fn begin(&self) -> Result<(), AppError> {
        let listing = self.claim(|state| {
            state.idle()?;
            self.core.unlocked().ok_or_else(locked)?;
            state.close();
            state.listing += 1;
            Ok((state.listing, state.generation))
        })?;
        let probes = self.core.backend.import_sources().await;
        let mut state = self.lock();
        if (state.listing, state.generation) != listing {
            return Ok(());
        }
        let result = match probes {
            Ok(probes) if probes == state.sources => return Ok(()),
            Ok(probes) => {
                state.sources = probes;
                Ok(())
            }
            Err(e) => {
                state.error = Some(error_text(&e));
                Err(failed(&e))
            }
        };
        drop(state);
        self.core.notify_only(ModelId::Import);
        result
    }

    fn begin_read(self: &Arc<Self>, kind: SourceKind, path: Option<String>) -> Result<Option<Arc<ImportRequest>>, AppError> {
        let working = self.core.busy.start();
        self.core.admit()?;
        let claimed = self.claim(|state| {
            state.idle()?;
            self.core.unlocked().ok_or_else(locked)?;
            state.generation += 1;
            state.loaded = None;
            state.notice = None;
            state.report = None;
            state.error = None;
            state.chosen = Some(kind);
            state.picked.extend(path.map(|path| (kind, path.into())));
            let Some(path) = state.path().cloned() else {
                state.step = ImportStep::Choose;
                return Ok(None);
            };
            state.step = ImportStep::Reading;
            state.reads += 1;
            Ok(Some((state.generation, source(kind, path))))
        })?;
        let Some((generation, source)) = claimed else { return Ok(None) };
        let claim = Claimed(self.clone(), generation, None);
        let task = self.core.spawn(async move {
            let _working = working;
            claim.0.read(generation, source).await
        });
        Ok(Some(Arc::new(ImportRequest(Mutex::new(Some(task))))))
    }

    async fn read(&self, generation: u64, source: ImportSource) -> Result<(), AppError> {
        let backend = &self.core.backend;
        let read = async {
            let batch = Arc::new(backend.read_import(source).await?);
            let preview = backend.preview_import(batch.clone()).await?;
            let groups = group_paths(&backend.groups().await?)
                .into_iter()
                .map(|(title, group)| Choice {
                    id: group.id.to_string(),
                    title,
                })
                .collect();
            Ok::<_, BackendError>((batch, preview, groups))
        }
        .await;
        let mut state = self.lock();
        if state.generation != generation {
            return Ok(());
        }
        let result = match read {
            Ok((batch, preview, groups)) => {
                state.step = ImportStep::Preview;
                state.loaded = Some(Loaded::new(batch, preview, groups));
                Ok(())
            }
            Err(e) => {
                state.step = ImportStep::Choose;
                state.error = Some(error_text(&e));
                Err(failed(&e))
            }
        };
        drop(state);
        self.core.notify_only(ModelId::Import);
        result
    }

    async fn joined(&self, target: &ImportGroup, paths: HashSet<GroupPath>) -> BResult<HashSet<Uuid>> {
        if paths.is_empty() {
            return Ok(HashSet::new());
        }
        let paths = match target {
            ImportGroup::Existing(id) => return Ok(HashSet::from([*id])),
            ImportGroup::New(name) => HashSet::from([(vec![name.clone()], None)]),
            ImportGroup::Keep => paths,
        };
        let backend = &self.core.backend;
        let groups = backend.groups().await?;
        let mut ids = HashSet::new();
        for (path, previous) in paths {
            let mut parent = None;
            if path.is_empty()
                && let Some(id) = previous
            {
                parent = backend.connection(id).await?.and_then(|p| p.group);
            }
            for name in path {
                let Some(group) = groups.iter().find(|g| g.parent == parent && g.name == name) else {
                    break;
                };
                parent = Some(group.id);
            }
            ids.extend(parent);
        }
        Ok(ids)
    }

    async fn approval(&self, target: ImportTarget) -> Result<Option<ImportApproval>, AppError> {
        let generation = self.core.unlocked().ok_or_else(locked)?;
        self.core.admit()?;
        let target = import_group(target)?;
        let paths = {
            let state = self.lock();
            let loaded = state.loaded.as_ref().filter(|_| state.step == ImportStep::Preview);
            loaded.ok_or_else(|| failed(&BackendError::Unavailable))?.paths()
        };
        let (names, approval) = async {
            let (mut names, mut approval) = (BTreeSet::new(), MoveApproval::default());
            for group in self.joined(&target, paths).await? {
                let keys = self.core.backend.keys_covering_group(group).await?;
                approval.add(group, &keys);
                names.extend(keys.into_iter().map(|key| key.name));
            }
            Ok::<_, BackendError>((Vec::from_iter(names), Arc::new(approval)))
        }
        .await
        .map_err(|e| failed(&e))?;
        if self.core.unlocked() != Some(generation) {
            return Err(locked());
        }
        Ok((!names.is_empty()).then(|| ImportApproval {
            text: ConfirmText {
                title: i18n::t("ui-ai-move-title"),
                message: i18n::tf("ui-ai-import-note", &[("keys", Arg::Str(i18n::list(&names, &i18n::current())))]),
                action: i18n::t("ui-ai-move"),
            },
            approval,
        }))
    }

    fn begin_commit(self: &Arc<Self>, target: ImportTarget, approval: Option<Arc<MoveApproval>>) -> Result<Arc<ImportRequest>, AppError> {
        let working = self.core.busy.start();
        self.core.admit()?;
        let group = import_group(target)?;
        let (generation, claim, unlocked, batch, choices, paths) = self.claim(|state| {
            let loaded = state.loaded.as_ref().filter(|_| state.step == ImportStep::Preview);
            let loaded = loaded.ok_or_else(|| failed(&BackendError::Unavailable))?;
            let unlocked = self.core.unlocked().ok_or_else(locked)?;
            let (batch, choices) = (loaded.batch.clone(), loaded.choices(group));
            let claimed = (state.generation, state.claims + 1, unlocked, batch, choices, loaded.paths());
            state.claims += 1;
            state.commits += 1;
            state.step = ImportStep::Committing;
            state.notice = None;
            state.error = None;
            Ok(claimed)
        })?;
        let claim = Claimed(self.clone(), generation, Some((claim, unlocked)));
        let task = self.core.spawn(async move {
            let _working = working;
            claim.0.commit(generation, batch, choices, paths, approval).await
        });
        Ok(Arc::new(ImportRequest(Mutex::new(Some(task)))))
    }

    async fn commit(
        &self,
        generation: u64,
        batch: Arc<Batch>,
        choices: ImportChoices,
        paths: HashSet<GroupPath>,
        approval: Option<Arc<MoveApproval>>,
    ) -> Result<(), AppError> {
        let backend = &self.core.backend;
        let result = async {
            approved(&**backend, self.joined(&choices.group, paths).await?, approval.as_deref()).await?;
            backend.commit_import(batch.clone(), choices).await
        }
        .await;
        match result {
            Ok(report) => {
                let mut read_back = Vec::new();
                for &index in &report.incomplete {
                    if let Some(id) = connection_of(&report, index) {
                        read_back.push((index, backend.connection(id).await.ok().flatten()));
                    }
                }
                drop(batch);
                self.complete(generation, |state| {
                    if let Some(loaded) = state.loaded.take() {
                        state.report = Some(loaded.report(&report, read_back));
                    }
                    state.step = ImportStep::Done;
                });
                self.hosts.refresh().await;
                Ok(())
            }
            Err(e @ BackendError::Unapproved { .. }) => {
                self.complete(generation, |state| state.step = ImportStep::Preview);
                Err(failed(&e))
            }
            Err(stale @ BackendError::Import(ImportFailure::Choice(RejectedChoice::StalePreview))) => {
                let fresh = backend.preview_import(batch).await;
                self.complete(generation, |state| {
                    state.step = ImportStep::Preview;
                    match fresh {
                        Ok(preview) => {
                            if let Some(loaded) = state.loaded.take() {
                                state.loaded = Some(loaded.rebase(preview));
                            }
                            state.notice = Some(Text::new("import-stale-reloaded"));
                        }
                        Err(e) => {
                            state.forget_passphrases();
                            state.error = Some(error_text(&e));
                        }
                    }
                });
                Err(failed(&stale))
            }
            Err(e) => {
                self.complete(generation, |state| {
                    state.step = ImportStep::Preview;
                    state.forget_passphrases();
                    state.error = Some(error_text(&e));
                });
                Err(failed(&e))
            }
        }
    }
}

struct Claimed(Arc<Inner>, u64, Option<(u64, u64)>);

impl Drop for Claimed {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        let mut changed = false;
        if let Some((claim, unlocked)) = self.2 {
            state.commits -= 1;
            changed = state.commits == 0;
            if state.claims == claim && (self.0.core.admit().is_err() || self.0.core.unlocked() != Some(unlocked)) {
                state.close();
                changed = true;
            }
        } else {
            state.reads -= 1;
        }
        if state.closing == Some(self.1) && state.generation == self.1 {
            state.close();
            changed = true;
        }
        drop(state);
        self.0.idle.notify_waiters();
        if changed {
            self.0.core.notify_only(ModelId::Import);
        }
    }
}

impl State {
    fn busy(&self) -> bool {
        self.reads != 0 || self.commits != 0
    }

    fn occupied(&self) -> bool {
        self.step == ImportStep::Reading || self.commits != 0
    }

    fn close(&mut self) {
        self.closing = None;
        self.generation += 1;
        self.step = ImportStep::Choose;
        self.chosen = None;
        self.picked.clear();
        self.loaded = None;
        self.notice = None;
        self.report = None;
        self.error = None;
    }

    fn forget_passphrases(&mut self) {
        for pick in self.loaded.iter_mut().flat_map(|loaded| &mut loaded.keys) {
            pick.passphrase = None;
        }
    }

    fn idle(&self) -> Result<(), AppError> {
        match self.step {
            ImportStep::Reading | ImportStep::Committing => Err(failed(&BackendError::Unavailable)),
            ImportStep::Choose | ImportStep::Preview | ImportStep::Done => Ok(()),
        }
    }

    fn kind(&self) -> SourceKind {
        let found = self.sources.iter().find(|probe| probe.exists).map(|probe| probe.kind);
        let default = if self.sources.is_empty() { SourceKind::SshConfig } else { SourceKind::Csv };
        self.chosen.or(found).unwrap_or(default)
    }

    fn path(&self) -> Option<&PathBuf> {
        let kind = self.kind();
        let found = self.sources.iter().find(|probe| probe.kind == kind && probe.exists);
        self.picked.get(&kind).or(found.and_then(|probe| probe.path.as_ref()))
    }

    fn snapshot(&self, lang: &str) -> ImportSnapshot {
        let sources = [SourceKind::SshConfig, SourceKind::FinalShell, SourceKind::Csv, SourceKind::Json]
            .into_iter()
            .map(|kind| {
                let probe = self.sources.iter().find(|probe| probe.kind == kind);
                SourceOption {
                    kind,
                    path: probe.and_then(|probe| probe.path.as_ref()).map(|path| path.display().to_string()),
                    available: matches!(kind, SourceKind::Csv | SourceKind::Json) || probe.is_some_and(|probe| probe.exists),
                    count: probe.and_then(|probe| probe.count).filter(|&n| n > 0),
                }
            })
            .collect();
        let (rows, keys, skipped, sections, summary, groups) = self.loaded.as_ref().map_or_else(Default::default, |loaded| {
            let preview = &loaded.preview;
            let rows = (0..preview.items.len()).map(|row| loaded.row(row, lang)).collect();
            let keys = preview
                .keys
                .iter()
                .zip(&loaded.keys)
                .enumerate()
                .map(|(i, (key, pick))| key_row(i, key, pick, lang))
                .collect();
            let skipped = preview
                .skipped
                .iter()
                .map(|skipped| SkippedRow {
                    name: skipped.name.clone(),
                    origin: origin_text(&skipped.origin),
                    reason: format!(
                        "{} · {}",
                        skip_text(skipped.reason).render(lang),
                        Text::new("ui-import-unsupported").render(lang)
                    ),
                })
                .collect();
            (rows, keys, skipped, loaded.sections(), loaded.summary(lang), loaded.groups.clone())
        });
        ImportSnapshot {
            form: self.listing,
            step: self.step,
            committing: self.commits > 0,
            sources,
            kind: self.kind(),
            path: self.path().map(|path| path.display().to_string()),
            rows,
            keys,
            skipped,
            sections,
            summary,
            groups,
            notice: self.notice.as_ref().map(|text| text.render(lang)),
            report: self.report.as_ref().map(|report| report.view(lang)),
            error: self.error.as_ref().map(|text| text.render(lang)),
        }
    }
}

impl Loaded {
    fn choose(&mut self, on: bool, rows: impl Fn(&PreviewItem) -> bool) -> bool {
        let items = &self.preview.items;
        let overwritten = items.iter().zip(&self.actions).filter(|(_, action)| **action == RowAction::Overwrite);
        let mut taken: HashSet<Uuid> = overwritten.filter_map(|(item, _)| target(item)).collect();
        let mut changed = false;
        for (item, action) in items.iter().zip(&mut self.actions).filter(|(item, _)| rows(item)) {
            let next = if on { offered(item) } else { RowAction::Skip };
            if *action != next && (!on || target(item).is_none_or(|id| taken.insert(id))) {
                *action = next;
                changed = true;
            }
        }
        changed
    }

    fn sections(&self) -> Vec<ImportSection> {
        let group = |origin: &Origin, group: String| match self.batch.source {
            Source::SshConfig => origin.file.display().to_string(),
            _ => group,
        };
        let rows = self.preview.items.iter().map(|item| (group(&item.origin, item.group.join(" / ")), true));
        let skipped = self.preview.skipped.iter().map(|skipped| (group(&skipped.origin, String::new()), false));
        let mut sections: Vec<ImportSection> = Vec::new();
        let mut places = HashMap::new();
        for (position, (group, row)) in rows.enumerate().chain(skipped.enumerate()) {
            let place = *places.entry(group.clone()).or_insert(sections.len());
            if place == sections.len() {
                sections.push(ImportSection {
                    group,
                    rows: Vec::new(),
                    skipped: Vec::new(),
                });
            }
            let section = &mut sections[place];
            if row { &mut section.rows } else { &mut section.skipped }.push(count(position));
        }
        sections
    }

    fn summary(&self, lang: &str) -> ImportSummary {
        let (items, skipped) = (&self.preview.items, self.preview.skipped.len());
        let offers = |action| items.iter().filter(|item| offered(item) == action).count();
        let chosen = |action| self.actions.iter().filter(|current| **current == action).count();
        let existing = items.iter().filter_map(target).collect::<HashSet<_>>().len();
        let (selected, ready) = (items.len() - chosen(RowAction::Skip), offers(RowAction::Create) + existing);
        let number = |n| Arg::Num(count(n).into());
        let counted = |id, n| Text::new(id).arg("n", number(n)).render(lang);
        ImportSummary {
            counts: vec![
                counted("ui-import-total-n", items.len() + skipped),
                counted("ui-import-ready-n", ready),
                counted("ui-import-existing-n", offers(RowAction::Overwrite)),
                counted("ui-import-unsupported-n", offers(RowAction::Skip) + skipped),
            ],
            selection: Text::new("ui-import-selected")
                .arg("n", number(selected))
                .arg("total", number(ready))
                .render(lang),
            selected: count(selected),
            ready: count(ready),
            duplicates: match chosen(RowAction::Overwrite) {
                _ if existing == 0 => None,
                0 => Some(DuplicateMode::Skip),
                n if n == existing => Some(DuplicateMode::Overwrite),
                _ => Some(DuplicateMode::Mixed),
            },
        }
    }

    fn new(batch: Arc<Batch>, preview: ImportPreview, groups: Vec<Choice>) -> Loaded {
        let actions = preview.items.iter().map(|item| row_action(item.default_action)).collect();
        let keys = preview.keys.iter().map(|key| KeyPick::default_for(&key.state)).collect();
        Loaded {
            batch,
            preview,
            groups,
            actions,
            keys,
        }
    }

    fn pick(&mut self, index: u32, selectable: impl Fn(&KeyPreview) -> bool) -> Result<&mut KeyPick, AppError> {
        let i = usize::try_from(index).ok().filter(|&i| self.preview.keys.get(i).is_some_and(&selectable));
        i.map(|i| &mut self.keys[i]).ok_or_else(|| app_error(&Text::new("import-key-fixed")))
    }

    fn name(&self, index: usize) -> String {
        let item = self.preview.items.iter().find(|item| item.index == index);
        item.map_or_else(|| index.to_string(), |item| item.name.clone())
    }

    fn paths(&self) -> HashSet<GroupPath> {
        let rows = self.preview.items.iter().zip(&self.actions);
        rows.filter(|(_, action)| **action != RowAction::Skip)
            .map(|(item, _)| (item.group.clone(), target(item)))
            .collect()
    }

    fn choices(&self, group: ImportGroup) -> ImportChoices {
        let actions = self
            .preview
            .items
            .iter()
            .zip(&self.actions)
            .map(|(item, &action)| (item.index, core_action(item, action)))
            .collect();
        let keys = self
            .preview
            .keys
            .iter()
            .zip(&self.keys)
            .filter(|(key, _)| tickable(&key.path, &key.state))
            .filter_map(|(key, pick)| {
                let (fingerprint, vault_key) = match &key.state {
                    KeyState::InVault { id, fingerprint } => (fingerprint.clone(), Some(*id)),
                    KeyState::Importable { fingerprint, .. } => (fingerprint.clone(), None),
                    KeyState::Unusable(_) => return None,
                };
                Some(KeyChoice {
                    path: key.path.clone(),
                    fingerprint,
                    vault_key,
                    import: pick.import,
                    passphrase: pick.passphrase.as_ref().map(|value| Zeroizing::new(value.as_str().to_owned())),
                })
            })
            .collect();
        ImportChoices { actions, keys, group }
    }

    fn rebase(self, preview: ImportPreview) -> Loaded {
        let Loaded {
            batch,
            preview: old,
            groups,
            actions: old_actions,
            keys: old_keys,
        } = self;
        let rows: HashMap<_, _> = old.items.iter().zip(old_actions).map(|(item, action)| (item.index, (item, action))).collect();
        let actions = preview
            .items
            .iter()
            .map(|item| {
                rows.get(&item.index)
                    .filter(|(before, _)| same_row(before, item))
                    .map_or_else(|| row_action(item.default_action), |(_, action)| *action)
            })
            .collect();
        let mut picks: HashMap<_, _> = old
            .keys
            .into_iter()
            .zip(old_keys)
            .filter(|(key, _)| !key.path.as_os_str().is_empty())
            .map(|(key, pick)| (key.path, (key.state, pick)))
            .collect();
        let keys = preview
            .keys
            .iter()
            .map(|key| {
                picks
                    .remove(&key.path)
                    .filter(|(state, _)| *state == key.state)
                    .map_or_else(|| KeyPick::default_for(&key.state), |(_, pick)| pick)
            })
            .collect();
        Loaded {
            batch,
            preview,
            groups,
            actions,
            keys,
        }
    }

    fn row(&self, row: usize, lang: &str) -> ImportRow {
        let item = &self.preview.items[row];
        let render = |text: Text| text.render(lang);
        let mut details = match &item.duplicate {
            None => Vec::new(),
            Some(Duplicate::Existing { id, name, changes, .. }) => {
                let others: Vec<&str> = self
                    .preview
                    .items
                    .iter()
                    .filter(|other| other.index != item.index && target(other) == Some(*id))
                    .map(|other| other.name.as_str())
                    .collect();
                let text = if others.is_empty() {
                    Text::new("import-duplicate-existing")
                } else {
                    Text::new("import-duplicate-shared").arg("others", Arg::Str(i18n::list(&others, &i18n::current())))
                };
                let text = render(text.arg("name", Arg::Str(name.clone())));
                std::iter::once(text).chain(changes.iter().map(|&change| render(change_text(change)))).collect()
            }
            Some(Duplicate::InBatch { first }) => vec![render(Text::new("import-duplicate-batch").arg("name", Arg::Str(self.name(*first))))],
        };
        details.extend(item.incomplete.iter().map(|reason| render(incomplete_text(reason))));
        let status = render(Text::new(match self.actions[row] {
            RowAction::Skip if target(item).is_some() => "import-status-existing",
            RowAction::Skip => "import-status-skip",
            RowAction::Overwrite => "import-status-overwrite",
            RowAction::Create if item.incomplete.iter().any(|r| matches!(r, Incomplete::UnsupportedMatch { .. })) => "import-status-match",
            RowAction::Create if item.user.is_empty() => "import-status-user",
            RowAction::Create
                if item.incomplete.iter().any(|r| {
                    matches!(
                        r,
                        Incomplete::KeyNotFound { .. }
                            | Incomplete::KeyUnusable {
                                problem: rokan_core::import::KeyProblem::Missing,
                                ..
                            }
                    )
                }) =>
            {
                "import-status-key"
            }
            RowAction::Create => "import-status-create",
        }));
        let password = item.has_password.then(|| render(Text::new("ui-import-has-password")));
        let mut help = std::iter::once(&status)
            .chain(&details)
            .chain(&password)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        if !item.ignored.is_empty() {
            let ignored = format!("{} {}", render(Text::new("ui-import-ignored")), i18n::list(&item.ignored, &i18n::current()));
            help = format!("{help}\n{ignored}");
            details.push(ignored);
        }
        ImportRow {
            index: u32::try_from(item.index).unwrap_or(u32::MAX),
            name: item.name.clone(),
            host: item.host.clone(),
            port: item.port,
            user: item.user.clone(),
            notes: item.notes.clone(),
            auth: item.auth.iter().map(|auth| render(self.auth_text(auth))).collect::<Vec<_>>().join(" · "),
            jump: item.jump.iter().map(|&hop| self.name(hop)).collect(),
            proxy: item.proxy.as_ref().map(proxy_summary),
            proxy_password: item.has_proxy_password,
            origin: origin_text(&item.origin),
            status,
            action: self.actions[row],
            selectable: offered(item) != RowAction::Skip,
            details,
            help,
            blocked_by: item.blocked_by.clone(),
        }
    }

    fn auth_text(&self, auth: &AuthPreview) -> Text {
        let file = match auth {
            AuthPreview::Key { key, .. } => self.preview.keys.get(*key).and_then(|key| key.path.file_name()),
            _ => None,
        };
        match file {
            Some(file) => Text::new("import-auth-key-file").arg("file", Arg::Str(file.to_string_lossy().into_owned())),
            None => auth_text(auth),
        }
    }

    fn report(&self, report: &ImportReport, read_back: Vec<(usize, Option<ConnectionProfile>)>) -> Report {
        let entry = |index: usize, reason: Reason| {
            connection_of(report, index).map(|id| Entry {
                id,
                name: self.name(index),
                reason,
            })
        };
        let password_failed = report
            .password_failed
            .iter()
            .filter_map(|&index| entry(index, Reason::PasswordFailed))
            .collect();
        let warnings = read_back
            .into_iter()
            .filter_map(|(index, profile)| entry(index, profile.map_or(Reason::Unavailable, |profile| Reason::Warnings(profile.incomplete))))
            .collect();
        Report {
            created: count(report.created.len()),
            overwritten: count(report.overwritten.len()),
            keys: count(report.keys_imported.len()),
            password_failed,
            warnings,
        }
    }
}

impl KeyPick {
    fn default_for(state: &KeyState) -> KeyPick {
        KeyPick {
            import: !matches!(state, KeyState::Unusable(_)),
            passphrase: None,
        }
    }
}

impl Reason {
    fn render(&self, lang: &str) -> String {
        match self {
            Reason::PasswordFailed => Text::new("import-password-failed").render(lang),
            Reason::Warnings(reasons) => reasons.iter().map(|reason| incomplete_text(reason).render(lang)).collect::<Vec<_>>().join("\n"),
            Reason::Unavailable => Text::new("import-reason-unavailable").render(lang),
        }
    }
}

impl Report {
    fn view(&self, lang: &str) -> ReportView {
        let entries = |entries: &[Entry]| {
            entries
                .iter()
                .map(|entry| ReportEntry {
                    id: entry.id.to_string(),
                    name: entry.name.clone(),
                    reason: entry.reason.render(lang),
                })
                .collect()
        };
        ReportView {
            created: self.created,
            overwritten: self.overwritten,
            keys: self.keys,
            password_failed: entries(&self.password_failed),
            warnings: entries(&self.warnings),
        }
    }
}

fn source(kind: SourceKind, path: PathBuf) -> ImportSource {
    match kind {
        SourceKind::SshConfig => ImportSource::SshConfig { config: path },
        SourceKind::FinalShell => ImportSource::FinalShell { dir: path },
        SourceKind::Csv => ImportSource::Csv { file: path },
        SourceKind::Json => ImportSource::Json { file: path },
    }
}

fn import_group(target: ImportTarget) -> Result<ImportGroup, AppError> {
    Ok(match target {
        ImportTarget::Keep => ImportGroup::Keep,
        ImportTarget::Existing { id } => ImportGroup::Existing(id.parse().map_err(|_| failed(&BackendError::Connection(ConnectionError::NotFound)))?),
        ImportTarget::New { name } => ImportGroup::New(name),
    })
}

fn target(item: &PreviewItem) -> Option<Uuid> {
    match item.duplicate {
        Some(Duplicate::Existing { id, .. }) => Some(id),
        _ => None,
    }
}

fn offered(item: &PreviewItem) -> RowAction {
    match item.duplicate {
        None => RowAction::Create,
        Some(Duplicate::Existing { .. }) => RowAction::Overwrite,
        Some(Duplicate::InBatch { .. }) => RowAction::Skip,
    }
}

fn row_action(action: Action) -> RowAction {
    match action {
        Action::Skip => RowAction::Skip,
        Action::Create => RowAction::Create,
        Action::Overwrite { .. } => RowAction::Overwrite,
    }
}

fn core_action(item: &PreviewItem, action: RowAction) -> Action {
    match (action, &item.duplicate) {
        (RowAction::Create, _) => Action::Create,
        (
            RowAction::Overwrite,
            Some(Duplicate::Existing {
                id, revision, edit_version, ..
            }),
        ) => Action::Overwrite {
            id: *id,
            revision: *revision,
            edit_version: *edit_version,
        },
        (RowAction::Skip | RowAction::Overwrite, _) => Action::Skip,
    }
}

fn same_row(before: &PreviewItem, now: &PreviewItem) -> bool {
    let same_target = match (&before.duplicate, &now.duplicate) {
        (
            Some(Duplicate::Existing {
                id,
                revision,
                edit_version,
                changes,
                ..
            }),
            Some(Duplicate::Existing {
                id: now_id,
                revision: now_revision,
                edit_version: now_edit_version,
                changes: now_changes,
                ..
            }),
        ) => (id, revision, edit_version, changes) == (now_id, now_revision, now_edit_version, now_changes),
        (before, now) => before == now,
    };
    before.origin == now.origin && same_target
}

fn tickable(path: &Path, state: &KeyState) -> bool {
    !path.as_os_str().is_empty() && !matches!(state, KeyState::Unusable(_))
}

fn connection_of(report: &ImportReport, index: usize) -> Option<Uuid> {
    report.created.iter().chain(&report.overwritten).find(|(i, _)| *i == index).map(|(_, id)| *id)
}

fn key_row(i: usize, key: &KeyPreview, pick: &KeyPick, lang: &str) -> ImportKeyRow {
    let (state, vault_key) = match &key.state {
        KeyState::InVault { id, .. } => (Text::new("import-key-in-vault"), Some(id.to_string())),
        KeyState::Importable { .. } => (Text::new("import-key-importable"), None),
        KeyState::Unusable(problem) => (Text::new("import-key-problem").arg("problem", Arg::Str(problem_name(*problem).into())), None),
    };
    ImportKeyRow {
        index: count(i),
        path: (!key.path.as_os_str().is_empty()).then(|| key.path.display().to_string()),
        vault_key,
        state: state.render(lang),
        encrypted: matches!(key.state, KeyState::Importable { encrypted: true, .. }),
        import: pick.import,
        passphrase_set: pick.passphrase.is_some(),
        usable: !matches!(key.state, KeyState::Unusable(_)),
    }
}

fn auth_text(auth: &AuthPreview) -> Text {
    match auth {
        AuthPreview::Password => Text::new("hosts-auth-password"),
        AuthPreview::Key { .. } => Text::new("hosts-auth-key"),
        AuthPreview::Agent | AuthPreview::AgentPath(_) => Text::new("hosts-auth-agent"),
        AuthPreview::KeyboardInteractive => Text::new("hosts-auth-keyboard-interactive"),
    }
}

fn change_text(change: Change) -> Text {
    match change {
        Change::Jump => Text::new("import-change-jump"),
        Change::Proxy => Text::new("import-change-proxy"),
        Change::Auth => Text::new("import-change-auth"),
    }
}

fn skip_text(reason: SkipReason) -> Text {
    match reason {
        SkipReason::NoHost => Text::new("import-skip-no-host"),
        SkipReason::Trashed => Text::new("import-skip-trashed"),
        SkipReason::NotSsh => Text::new("import-skip-not-ssh"),
        SkipReason::InvalidHost => Text::new("import-skip-invalid-host"),
        SkipReason::InvalidRow => Text::new("import-skip-invalid-row"),
    }
}

fn proxy_summary(proxy: &ProxyConfig) -> String {
    let scheme = match proxy.kind {
        ProxyKind::Socks5 => "socks5",
        ProxyKind::Http => "http",
    };
    let user = proxy.user.as_ref().map_or_else(String::new, |user| format!("{user}@"));
    let host = if proxy.host.contains(':') {
        format!("[{}]", proxy.host)
    } else {
        proxy.host.clone()
    };
    format!("{scheme}://{user}{host}:{}", proxy.port)
}

fn origin_text(origin: &Origin) -> String {
    match origin.line {
        Some(line) => format!("{}:{line}", origin.file.display()),
        None => origin.file.display().to_string(),
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests;
