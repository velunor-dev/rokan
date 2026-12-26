//! Keep metadata and filter indexes separate from one-shot results. Editing, revealing a
//! field and refreshing lists have independent generations. Reserve work before dispatch.
//! A pending overwrite owns its installation guard until answered or abandoned.
//! A key expires without an event. While the apps show keys, one task sleeps until the next expiry and raises the
//! catalog version; an expiry passed unseen raises it when the keys are shown again. The task looks at the clock at
//! least once a minute, because a sleep does not follow a computer that slept or a clock that was set.

use super::*;
use crate::deployments::PromptAnswer;
use crate::format::{DateStyle, display_date};
use crate::sessions::ConfirmText;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::task::AbortHandle;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn secret_delete_title(name: String) -> String {
    i18n::tf("ui-ai-secret-delete-title", &[("name", Arg::Str(name))])
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn tier_label(tier: Tier) -> String {
    let source = match tier {
        Tier::Full => access::Tier::Full,
        Tier::ReadOnly => access::Tier::ReadOnly,
    };
    i18n::t(tier_info(source).1)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_label(desktop: DesktopTier) -> String {
    i18n::t(match desktop {
        DesktopTier::None => "ai-desktop-none",
        DesktopTier::View => "ai-desktop-view",
        DesktopTier::Control => "ai-desktop-control",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_note(desktop: DesktopTier) -> String {
    i18n::t(match desktop {
        DesktopTier::None => "ai-desktop-none-note",
        DesktopTier::View => "ai-desktop-view-note",
        DesktopTier::Control => "ai-desktop-control-note",
    })
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeyAbility {
    pub text: String,
    pub allowed: bool,
}

/// What a key allows and what it does not, in the order shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn key_abilities(tier: Tier, desktop: DesktopTier) -> Vec<KeyAbility> {
    let abilities = [
        ("ui-ai-read", true),
        ("ai-can-run", tier == Tier::Full),
        ("ai-can-view-desktop", desktop != DesktopTier::None),
        ("ai-can-control-desktop", desktop == DesktopTier::Control),
    ];
    abilities.map(|(id, allowed)| KeyAbility { text: i18n::t(id), allowed }).into()
}

/// The note of a host whose user stopped AI at this time, in Unix seconds.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_stopped(at: u64) -> String {
    i18n::tf("desktop-ai-stopped", &[("when", Arg::Str(display_date(at as i64, DateStyle::Modified, None)))])
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AiSection {
    #[default]
    Keys,
    Secrets,
    Calls,
    Clients,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AiSheet {
    Key,
    Secret,
    SecretPreview,
    Arguments,
}

#[derive(Default, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AiCatalog {
    pub keys: Vec<KeyRow>,
    pub secrets: Vec<PlatformSecretRow>,
    pub pauses: Vec<PauseRow>,
}

#[derive(Default, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AiSnapshot {
    pub section: AiSection,
    pub selection: Option<String>,
    pub secret_selection: Option<String>,
    pub selected: Option<KeyRow>,
    pub selected_secret: Option<PlatformSecretRow>,
    pub paused_key_count: u32,
    pub catalog_version: u64,
    pub history_version: u64,
    pub records_version: u64,
    pub record_table: crate::containers::ResourceTable,
    pub filter: CallFilter,
    pub count: u32,
    pub sheet: Option<AiSheet>,
    pub editing: Option<KeyRow>,
    pub presentation: u64,
    pub detail: u64,
    pub saving: bool,
    pub installing: bool,
    pub cli: Option<InstallResult>,
    pub skill: Option<String>,
    pub imported_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallParty {
    pub name: String,
    pub id: String,
}

#[derive(Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallParties {
    pub keys: Vec<CallParty>,
    pub hosts: Vec<CallParty>,
}

pub fn parties<'a>(ids: impl Iterator<Item = &'a String>, name: impl Fn(&String) -> String) -> Vec<CallParty> {
    let ids: HashSet<_> = ids.collect();
    let mut list: Vec<_> = ids
        .into_iter()
        .map(|id| CallParty {
            name: name(id),
            id: id.clone(),
        })
        .collect();
    list.sort();
    list
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallPage {
    pub version: u64,
    pub records_version: u64,
    pub records: Option<Vec<CallRow>>,
    pub indices: Vec<u32>,
}

#[derive(Default)]
pub(super) struct View {
    state: AiSnapshot,
    catalog: AiCatalog,
    history: Vec<CallRow>,
    indices: Vec<usize>,
    revision: u64,
    feedback: u64,
    history_request: u64,
    created: Option<String>,
    disclosed: bool,
    editing_secret: Option<String>,
    source: Option<Arc<EnvSource>>,
    imported: Option<Arc<EnvSource>>,
    visible: bool,
    expiry: Option<i64>,
    wake: Option<AbortHandle>,
}

impl View {
    fn dismiss(&mut self) {
        self.state.presentation += 1;
        self.state.detail += 1;
        self.disclosed = false;
        self.state.sheet = None;
        self.state.editing = None;
        self.state.error = None;
        self.created = None;
        self.editing_secret = None;
        self.source = None;
    }

    fn select(&mut self, id: Option<String>) {
        self.state.selected = self.catalog.keys.iter().find(|r| Some(&r.id) == id.as_ref()).cloned();
        self.state.selection = self.state.selected.as_ref().map(|r| r.id.clone());
    }

    fn select_secret(&mut self, id: Option<String>) {
        let row = self.catalog.secrets.iter().find(|r| Some(&r.id) == id.as_ref()).cloned();
        if self.state.selected_secret != row {
            self.state.detail += 1;
            self.disclosed = false;
            self.state.secret_selection = row.as_ref().map(|r| r.id.clone());
            self.state.selected_secret = row;
        }
    }

    fn permits(&self, id: &str, name: &str, ticket: u64) -> bool {
        self.state.detail == ticket
            && self.state.section == AiSection::Secrets
            && self
                .state
                .selected_secret
                .as_ref()
                .is_some_and(|row| row.id == id && row.vars.iter().any(|v| v == name))
    }

    fn filter(&mut self) {
        let f = &self.state.filter;
        self.indices.clear();
        self.indices.extend(self.history.iter().enumerate().filter_map(|(i, r)| {
            ((f.key_id.is_none() || f.key_id == r.key_id)
                && (f.connection_id.is_none() || f.connection_id == r.connection_id)
                && f.result.is_none_or(|result| result == r.result))
            .then_some(i)
        }));
        self.state.count = self.indices.len() as u32;
        self.state.history_version += 1;
    }

    fn replace_history(&mut self, rows: Vec<CallRow>) {
        let version = self.state.records_version;
        self.state.record_table.replace(&mut self.state.records_version, &mut self.history, rows);
        if version != self.state.records_version {
            self.filter();
        }
    }
}

pub(super) fn today(rows: &[CallRow], now: jiff::ZonedDateTime) -> u32 {
    let Ok(start) = now.start_of_day() else { return 0 };
    let day = start.timestamp().as_second()..=now.timestamp().as_second();
    rows.iter().filter(|row| day.contains(&row.at)).count() as u32
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AiResult {
    Done,
    Approved {
        approval: Arc<MoveApproval>,
    },
    Ask {
        prompt: Arc<AiPrompt>,
    },
    Created {
        ticket: u64,
        key: CreatedKey,
    },
    Draft {
        ticket: u64,
        row: Option<PlatformSecretRow>,
        vars: Vec<SecretVar>,
        source: Option<Arc<EnvSource>>,
    },
    Arguments {
        ticket: u64,
        text: String,
    },
    Variable {
        ticket: u64,
        value: String,
    },
    Trash {
        source: Arc<EnvSource>,
        path: Option<String>,
    },
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct AiRequest {
    result: Mutex<Option<tokio::task::JoinHandle<Result<AiResult, AppError>>>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiRequest {
    pub async fn wait(&self) -> Result<AiResult, AppError> {
        let task = self.result.lock().unwrap().take().ok_or_else(unavailable)?;
        task.await.map_err(|_| unavailable())?
    }
}

fn unavailable() -> AppError {
    failed(&BackendError::Unavailable)
}

impl AiModel {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>) -> Self {
        Self {
            core,
            hosts,
            view: Default::default(),
        }
    }
    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap()
    }
    fn edit<T>(&self, change: impl FnOnce(&mut View) -> T) -> T {
        let mut view = self.view();
        let old = view.state.clone();
        let result = change(&mut view);
        let changed = view.state != old;
        drop(view);
        if changed {
            self.core.notify_only(ModelId::Ai);
        }
        result
    }
    pub(crate) fn forget(&self) {
        self.edit(|v| {
            if let Some(task) = v.wake.take() {
                task.abort()
            }
            let s = &v.state;
            let state = AiSnapshot {
                section: s.section,
                presentation: s.presentation + 1,
                detail: s.detail + 1,
                catalog_version: s.catalog_version + 1,
                history_version: s.history_version + 1,
                records_version: s.records_version + 1,
                ..Default::default()
            };
            *v = View {
                state,
                revision: v.revision + 1,
                feedback: v.feedback + 1,
                history_request: v.history_request + 1,
                visible: v.visible,
                ..Default::default()
            };
        });
    }

    fn follow_expiry(&self, v: &mut View) {
        if let Some(task) = v.wake.take() {
            task.abort()
        }
        let now = jiff::Timestamp::now().as_second();
        if v.expiry.is_some_and(|at| at <= now) {
            v.state.catalog_version += 1;
        }
        let AiCatalog { keys, secrets, .. } = &mut v.catalog;
        for secret in secrets {
            secret.key_count = keys.iter().filter(|key| key.active(now) && key.secret_ids.contains(&secret.id)).count() as u32
        }
        v.select_secret(v.state.secret_selection.clone());
        v.expiry = v.catalog.keys.iter().filter(|key| key.active(now)).filter_map(|key| key.expires_at).min();
        if let Some(at) = v.expiry.filter(|_| v.visible) {
            let model = self.clone();
            let wake = self.core.runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(at.abs_diff(now).min(60))).await;
                model.edit(|v| model.follow_expiry(v))
            });
            v.wake = Some(wake.abort_handle())
        }
    }

    fn launch(&self, job: impl Future<Output = Result<AiResult, AppError>> + Send + 'static) -> Arc<AiRequest> {
        Arc::new(AiRequest {
            result: Mutex::new(Some(self.core.spawn(job))),
        })
    }

    fn request<F: Future<Output = Result<AiResult, AppError>> + Send + 'static>(&self, origin: Option<u64>, work: impl FnOnce(Self) -> F) -> Arc<AiRequest> {
        let Some((ticket, detail, feedback)) = self.edit(|v| {
            if origin.is_some_and(|ticket| ticket != v.state.presentation || self.core.unlocked().is_none()) {
                return None;
            }
            v.feedback += 1;
            v.state.error = None;
            Some((v.state.presentation, v.state.detail, v.feedback))
        }) else {
            return self.launch(async { Ok(AiResult::Done) });
        };
        let model = self.clone();
        let job = work(model.clone());
        self.launch(async move {
            let result = job.await;
            if let Err(error) = &result {
                model.present(ticket, |v| {
                    if v.feedback == feedback && v.state.detail == detail {
                        v.state.error = Some(error.to_string())
                    }
                });
            }
            result
        })
    }

    fn dispatch<F: Future<Output = Result<AiResult, AppError>> + Send + 'static>(&self, work: impl FnOnce(Self) -> F) -> Arc<AiRequest> {
        self.dispatch_at(None, work)
    }

    fn dispatch_at<F: Future<Output = Result<AiResult, AppError>> + Send + 'static>(
        &self,
        origin: Option<u64>,
        work: impl FnOnce(Self) -> F,
    ) -> Arc<AiRequest> {
        let epoch = self.core.unlocked();
        self.request(origin, move |model| {
            let job = work(model.clone());
            async move {
                if epoch.is_none() || model.core.unlocked() != epoch {
                    return Err(locked());
                }
                let result = job.await;
                if model.core.unlocked() != epoch {
                    return Err(locked());
                }
                result
            }
        })
    }

    fn refresh(&self, keys_only: bool, select: Option<String>) -> Arc<AiRequest> {
        let (revision, history) = {
            let mut v = self.view();
            v.revision += 1;
            if !keys_only {
                v.history_request += 1;
            }
            (v.revision, v.history_request)
        };
        self.dispatch(move |model| async move {
            let keys = model.keys().await?;
            let extra = if keys_only {
                None
            } else {
                Some((model.platform_secrets().await?, model.pauses().await?, model.calls(Default::default()).await?))
            };
            model.edit(|v| {
                if v.revision != revision || model.core.unlocked().is_none() {
                    return;
                }
                let mut changed = keys != v.catalog.keys;
                v.catalog.keys = keys;
                v.state.paused_key_count = v.catalog.keys.iter().filter(|r| r.paused && r.revoked_at.is_none()).count() as u32;
                v.select(v.created.clone().or_else(|| v.state.selection.clone()));
                if v.state.selected.is_none() {
                    v.select(v.catalog.keys.first().map(|r| r.id.clone()));
                }
                if let Some((secrets, pauses, rows)) = extra {
                    changed |= secrets != v.catalog.secrets || pauses != v.catalog.pauses;
                    v.catalog.secrets = secrets;
                    v.catalog.pauses = pauses;
                    let id = select
                        .and_then(|name| v.catalog.secrets.iter().find(|r| r.name == name).map(|r| r.id.clone()))
                        .or_else(|| v.state.secret_selection.clone());
                    v.select_secret(id);
                    if v.state.selected_secret.is_none() {
                        v.select_secret(v.catalog.secrets.first().map(|r| r.id.clone()));
                    }
                    if history == v.history_request {
                        v.replace_history(rows);
                    }
                }
                if changed {
                    v.state.catalog_version += 1;
                    v.expiry = None;
                }
                model.follow_expiry(v)
            });
            Ok(AiResult::Done)
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiModel {
    pub fn state(&self) -> AiSnapshot {
        self.core.snapshot(|| self.view().state.clone(), |s| *s = Default::default())
    }
    pub fn catalog(&self) -> AiCatalog {
        self.core.snapshot(|| self.view().catalog.clone(), |c| *c = Default::default())
    }
    pub fn set_visible(&self, visible: bool) {
        self.edit(|v| {
            if v.visible != visible {
                v.visible = visible;
                self.follow_expiry(v)
            }
        })
    }
    pub fn call_rows(&self, offset: u32, limit: u32, records_version: u64) -> CallPage {
        self.core.snapshot(
            || {
                let v = self.view();
                let limit = limit.min(v.state.record_table.block_size);
                CallPage {
                    version: v.state.history_version,
                    records_version: v.state.records_version,
                    records: (records_version != v.state.records_version)
                        .then(|| v.history.iter().skip(offset as usize).take(limit as usize).cloned().collect()),
                    indices: v.indices.iter().skip(offset as usize).take(limit as usize).map(|&i| i as u32).collect(),
                }
            },
            |p| {
                p.version = 0;
                p.records_version = 0;
                p.records = Some(vec![]);
                p.indices.clear();
            },
        )
    }
    pub fn call_parties(&self) -> CallParties {
        self.core.snapshot(
            || {
                let hosts: HashMap<_, _> = self.hosts.names().into_iter().map(|(id, name, _)| (id.to_string(), name)).collect();
                let v = self.view();
                let keys: HashMap<_, _> = v.catalog.keys.iter().map(|key| (&key.id, &key.name)).collect();
                CallParties {
                    keys: parties(v.history.iter().filter_map(|row| row.key_id.as_ref()), |id| {
                        keys.get(id).map_or(id, |name| *name).clone()
                    }),
                    hosts: parties(v.history.iter().filter_map(|row| row.connection_id.as_ref()), |id| {
                        hosts.get(id).unwrap_or(id).clone()
                    }),
                }
            },
            |p| *p = Default::default(),
        )
    }
    pub fn display_epoch(&self) -> Option<u64> {
        self.core.unlocked()
    }
    pub fn calls_today(&self) -> u32 {
        let now = jiff::Timestamp::now().to_zoned_datetime(rokan_core::zone::system());
        let v = self.view();
        if self.core.unlocked().is_none() { 0 } else { today(&v.history, now) }
    }
    pub fn reload(&self, keys_only: bool) -> Arc<AiRequest> {
        self.refresh(keys_only, None)
    }
    pub fn refresh_history(&self) -> Arc<AiRequest> {
        let ticket = {
            let mut v = self.view();
            v.history_request += 1;
            v.history_request
        };
        let model = self.clone();
        let epoch = self.core.unlocked();
        self.launch(async move {
            if epoch.is_none() || model.core.unlocked() != epoch {
                return Err(locked());
            }
            let rows = model.calls(Default::default()).await?;
            model.edit(|v| {
                if ticket == v.history_request && model.core.unlocked().is_some() {
                    v.replace_history(rows)
                }
            });
            Ok(AiResult::Done)
        })
    }
    pub fn set_filter(&self, filter: CallFilter) {
        self.edit(|v| {
            if v.state.filter != filter && self.core.unlocked().is_some() {
                v.state.filter = filter;
                v.filter()
            }
        });
    }
    pub fn select_section(&self, section: AiSection) {
        self.edit(|v| {
            if v.state.section != section {
                v.dismiss();
                v.state.section = section;
            }
        });
    }
    pub fn select_key(&self, id: Option<String>) {
        self.edit(|v| v.select(id));
    }
    pub fn select_secret(&self, id: Option<String>) {
        self.edit(|v| v.select_secret(id));
    }
    pub fn dismiss(&self) {
        let mut view = self.view();
        let changed = view.state.sheet.is_some() || view.state.error.is_some() || view.disclosed;
        view.dismiss();
        drop(view);
        if changed {
            self.core.notify_only(ModelId::Ai);
        }
    }
    pub fn conceal_secrets(&self) {
        self.edit(|v| {
            if v.disclosed {
                v.state.detail += 1;
                v.disclosed = false;
            }
        });
    }
    pub fn set_error(&self, message: Option<String>) {
        self.edit(|v| {
            if self.core.unlocked().is_some() {
                v.feedback += 1;
                v.state.error = message
            }
        });
    }
    pub fn edit_key(&self, key: Option<KeyRow>) {
        self.edit(|v| {
            if self.core.unlocked().is_some() {
                v.dismiss();
                v.state.sheet = Some(AiSheet::Key);
                v.state.editing = key;
            }
        });
    }
    pub fn presented(&self, ticket: u64) -> bool {
        self.view().state.presentation == ticket && self.core.unlocked().is_some()
    }
    pub fn permits_variable(&self, id: String, name: String, ticket: u64) -> bool {
        self.view().permits(&id, &name, ticket) && self.core.unlocked().is_some()
    }
    pub fn read_variable(&self, id: String, name: String, ticket: u64) -> Option<Arc<AiRequest>> {
        let mut view = self.view();
        if !view.permits(&id, &name, ticket) || self.core.unlocked().is_none() {
            return None;
        }
        view.disclosed = true;
        drop(view);
        Some(self.dispatch(move |model| async move {
            if !model.view().permits(&id, &name, ticket) {
                return Ok(AiResult::Done);
            }
            let key = parse(id.clone())?;
            let vars = model.run(move |b| b.secret_values(key)).await?;
            if model.permits_variable(id, name.clone(), ticket)
                && let Some((_, value)) = vars.into_iter().find(|(k, _)| k == &name)
            {
                return Ok(AiResult::Variable {
                    ticket,
                    value: value.as_str().to_owned(),
                });
            }
            Ok(AiResult::Done)
        }))
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeyDraftInput {
    pub name: String,
    pub tier: Tier,
    pub desktop: DesktopTier,
    pub scope: Scope,
    pub expires_at: Option<i64>,
    pub secret_ids: Vec<String>,
}

struct Working {
    model: AiModel,
    epoch: u64,
    installing: bool,
}
impl Drop for Working {
    fn drop(&mut self) {
        self.model.edit(|v| {
            if self.model.core.unlocked() == Some(self.epoch) {
                if self.installing {
                    v.state.installing = false;
                } else {
                    v.state.saving = false;
                }
            }
        });
    }
}

impl AiModel {
    fn reserve(&self, installing: bool, prepare: impl FnOnce(&mut View) -> bool) -> Option<Working> {
        self.edit(|v| {
            let epoch = self.core.unlocked()?;
            if (if installing { v.state.installing } else { v.state.saving }) || !prepare(v) {
                return None;
            }
            if installing {
                v.state.installing = true;
            } else {
                v.state.saving = true;
            }
            v.state.error = None;
            Some(Working {
                model: self.clone(),
                epoch,
                installing,
            })
        })
    }

    fn present(&self, ticket: u64, edit: impl FnOnce(&mut View)) -> bool {
        self.edit(|v| {
            if v.state.presentation != ticket || self.core.unlocked().is_none() {
                return false;
            }
            edit(v);
            true
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiModel {
    pub fn configure_mcp(&self, enabled: bool, port: u16) -> Arc<AiRequest> {
        self.request(None, move |model| async move {
            model.set_mcp(enabled, port).await?;
            Ok(AiResult::Done)
        })
    }
    pub fn configure_mcp_port(&self, port: u16) -> Arc<AiRequest> {
        self.request(None, move |model| async move {
            model.configure(move |s| s.mcp_port = port).await?;
            Ok(AiResult::Done)
        })
    }
    pub fn configure_cli(&self, enabled: bool) -> Arc<AiRequest> {
        self.request(None, move |model| async move {
            model.set_cli(enabled).await?;
            Ok(AiResult::Done)
        })
    }
    pub fn enable_key(&self, id: Option<String>) -> Option<Arc<AiRequest>> {
        let guard = self.reserve(false, |_| true)?;
        Some(self.dispatch(move |model| async move {
            let _guard = guard;
            model.resume_keys(id.map(|id| vec![id])).await?;
            model.reload(true).wait().await
        }))
    }

    pub fn save_key(&self, ticket: u64, id: Option<String>, draft: KeyDraftInput) -> Option<Arc<AiRequest>> {
        let guard = self.reserve(false, |v| {
            v.created.is_none()
                && v.state.presentation == ticket
                && v.state.sheet == Some(AiSheet::Key)
                && v.state.editing.as_ref().map(|row| &row.id) == id.as_ref()
        })?;
        Some(self.dispatch(move |model| async move {
            let _guard = guard;
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            let KeyDraftInput {
                name,
                tier,
                desktop,
                scope,
                expires_at,
                secret_ids,
            } = draft;
            if let Some(id) = id {
                model.update_key(id, name, tier, desktop, scope, expires_at, secret_ids).await?;
                if !model.present(ticket, View::dismiss) {
                    return Ok(AiResult::Done);
                }
                return model.reload(false).wait().await;
            }
            let key = model.create_key(name, tier, desktop, scope, expires_at, secret_ids).await?;
            if !model.present(ticket, |v| v.created = Some(key.row.id.clone())) {
                return Ok(AiResult::Done);
            }
            let _ = model.reload(false).wait().await;
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            Ok(AiResult::Created { ticket, key })
        }))
    }

    pub fn begin_editor(&self) -> u64 {
        self.edit(|v| {
            v.dismiss();
            v.state.presentation
        })
    }
    pub fn edit_secret(&self, row: Option<PlatformSecretRow>) -> Arc<AiRequest> {
        let ticket = self.begin_editor();
        self.dispatch(move |model| async move {
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            let vars = if let Some(r) = &row {
                model.secret_values(r.id.clone()).await?
            } else {
                vec![SecretVar {
                    name: String::new(),
                    value: String::new(),
                }]
            };
            if !model.present(ticket, |v| {
                v.editing_secret = row.as_ref().map(|r| r.id.clone());
                v.state.sheet = Some(AiSheet::Secret);
            }) {
                return Ok(AiResult::Done);
            }
            Ok(AiResult::Draft {
                ticket,
                row,
                vars,
                source: None,
            })
        })
    }
    pub fn preview_secret(&self, ticket: u64, path: String) -> Option<Arc<AiRequest>> {
        if !self.presented(ticket) {
            return None;
        }
        Some(self.dispatch(move |model| async move {
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            let EnvPreview { vars, source } = model.parse_env_file(path).await?;
            if !model.present(ticket, |v| {
                v.source = Some(source.clone());
                v.state.sheet = Some(AiSheet::SecretPreview)
            }) {
                return Ok(AiResult::Done);
            }
            Ok(AiResult::Draft {
                ticket,
                row: None,
                vars,
                source: Some(source),
            })
        }))
    }
    pub fn accept_import(&self) {
        self.edit(|v| {
            if v.state.sheet == Some(AiSheet::SecretPreview) {
                v.state.sheet = Some(AiSheet::Secret)
            }
        });
    }
    pub fn save_secret(&self, ticket: u64, id: Option<String>, draft: SecretDraftInput) -> Option<Arc<AiRequest>> {
        let draft = super::secrets::platform_draft(draft);
        if !secret_check(draft.name.clone(), draft.vars.iter().map(|(name, _)| name.clone()).collect()).valid {
            return None;
        }
        let guard = self.reserve(false, |v| {
            v.state.presentation == ticket && v.state.sheet == Some(AiSheet::Secret) && v.editing_secret == id
        })?;
        Some(self.dispatch(move |model| async move {
            let _guard = guard;
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            let name = draft.name.clone();
            model.save_draft(id, draft).await?;
            if !model.present(ticket, |v| {
                if let Some(source) = v.source.take() {
                    v.state.imported_path = Some(source.path());
                    v.imported = Some(source);
                }
                v.dismiss();
            }) {
                return Ok(AiResult::Done);
            }
            model.refresh(false, Some(name)).wait().await
        }))
    }
    pub fn dismiss_import_notice(&self) {
        self.edit(|v| {
            v.imported = None;
            v.state.imported_path = None;
        });
    }
    pub fn trash_import(&self) -> Option<Arc<AiRequest>> {
        let source = self.view().imported.clone()?;
        let guard = self.reserve(false, |_| true)?;
        Some(self.dispatch(move |model| async move {
            let _guard = guard;
            let path = model.trash_file(source.clone()).await?;
            if !model.current_import(source.clone()) {
                return Ok(AiResult::Done);
            }
            Ok(AiResult::Trash { source, path })
        }))
    }
    pub fn current_import(&self, source: Arc<EnvSource>) -> bool {
        self.view().imported.as_ref().is_some_and(|s| Arc::ptr_eq(s, &source)) && self.core.unlocked().is_some()
    }
    pub fn show_arguments(&self, id: String) -> Arc<AiRequest> {
        let ticket = self.begin_editor();
        self.dispatch(move |model| async move {
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            let text = model.call_args(id).await?;
            if !model.present(ticket, |v| v.state.sheet = Some(AiSheet::Arguments)) {
                return Ok(AiResult::Done);
            }
            Ok(AiResult::Arguments { ticket, text })
        })
    }
    pub fn install(&self) -> Option<Arc<AiRequest>> {
        let guard = self.reserve(true, |v| {
            v.state.cli = None;
            true
        })?;
        Some(self.dispatch(move |model| async move {
            let result = model.install_cli().await?;
            model.edit(|v| {
                if model.core.unlocked() == Some(guard.epoch) {
                    v.state.cli = Some(result)
                }
            });
            drop(guard);
            Ok(AiResult::Done)
        }))
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AiQuestion {
    DeleteSecret { id: String },
    Revoke { id: String },
    Resume { key: String, connection: String, host: String },
    Move { group: String },
    Clear,
    InstallSkill { dir: Option<String> },
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct AiPrompt {
    model: AiModel,
    ticket: u64,
    text: ConfirmText,
    identifier: String,
    grants: Vec<SecretGrant>,
    approval: Option<Arc<MoveApproval>>,
    pending: Mutex<Option<(AiQuestion, Option<Working>)>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiPrompt {
    pub fn text(&self) -> ConfirmText {
        self.text.clone()
    }
    pub fn identifier(&self) -> String {
        self.identifier.clone()
    }
    pub fn grants(&self) -> Vec<SecretGrant> {
        self.grants.clone()
    }
    pub fn current(&self) -> bool {
        self.model.presented(self.ticket) && self.pending.lock().unwrap().is_some()
    }
    pub fn answer(&self, answer: PromptAnswer) -> Arc<AiRequest> {
        let pending = self.pending.lock().unwrap().take();
        let Some((question, guard)) = pending.filter(|_| answer == PromptAnswer::Action) else {
            return self.model.launch(async { Ok(AiResult::Done) });
        };
        let (ticket, approval) = (self.ticket, self.approval.clone());
        self.model.dispatch_at(Some(ticket), move |model| async move {
            let _guard = guard;
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            match question {
                AiQuestion::Move { .. } => return Ok(approval.map_or(AiResult::Done, |approval| AiResult::Approved { approval })),
                AiQuestion::DeleteSecret { id } => model.delete_platform_secret(id).await?,
                AiQuestion::Revoke { id } => model.revoke_key(id).await?,
                AiQuestion::Resume { key, connection, .. } => model.confirm_pause(key, connection).await?,
                AiQuestion::Clear => {
                    model.clear_calls().await?;
                    model.edit(|v| {
                        v.state.filter = Default::default();
                        v.replace_history(vec![]);
                        if v.state.presentation == ticket {
                            v.dismiss();
                        }
                    });
                }
                AiQuestion::InstallSkill { dir } => {
                    let path = model.install_skill(dir, true).await?;
                    model.present(ticket, |v| v.state.skill = Some(path));
                    return Ok(AiResult::Done);
                }
            }
            model.reload(false).wait().await
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiModel {
    pub fn question(&self, action: AiQuestion) -> Arc<AiRequest> {
        let ticket = self.view().state.presentation;
        let guard = if matches!(action, AiQuestion::InstallSkill { .. }) {
            let Some(guard) = self.reserve(true, |v| {
                v.state.skill = None;
                true
            }) else {
                return self.launch(async { Ok(AiResult::Done) });
            };
            Some(guard)
        } else {
            None
        };
        self.dispatch(move |model| async move {
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            let (mut grants, mut approval) = (vec![], None);
            let (identifier, title, message, button) = match &action {
                AiQuestion::DeleteSecret { id } => {
                    let row = model.view().catalog.secrets.iter().find(|r| r.id == *id).cloned().ok_or_else(unavailable)?;
                    grants = model.secret_delete_impact(id.clone()).await?;
                    let mut message = i18n::t("ui-ai-secret-delete-note");
                    if !grants.is_empty() {
                        message.push('\n');
                        message.push_str(&i18n::t("ui-ai-secret-delete-impact"));
                    }
                    ("ai-secret-delete", secret_delete_title(row.name), message, "ui-ai-secret-delete")
                }
                AiQuestion::Revoke { id } => {
                    let view = model.view();
                    let row = view
                        .catalog
                        .keys
                        .iter()
                        .find(|r| r.id == *id && r.revoked_at.is_none())
                        .ok_or_else(unavailable)?;
                    (
                        "ai-revoke",
                        i18n::tf("ui-ai-revoke-title", &[("name", Arg::Str(row.name.clone()))]),
                        i18n::t("ui-ai-revoke-note"),
                        "ui-ai-revoke",
                    )
                }
                AiQuestion::Resume { key, connection, host } => {
                    let view = model.view();
                    let Some(row) = view.catalog.keys.iter().find(|r| r.id == *key && r.revoked_at.is_none()) else {
                        return Ok(AiResult::Done);
                    };
                    if !view.catalog.pauses.iter().any(|p| p.key_id == *key && p.connection_id == *connection) {
                        return Ok(AiResult::Done);
                    }
                    (
                        "ai-resume",
                        i18n::t("ui-ai-resume-title"),
                        i18n::tf("ui-ai-resume-note", &[("key", Arg::Str(row.name.clone())), ("host", Arg::Str(host.clone()))]),
                        "ui-ai-resume",
                    )
                }
                AiQuestion::Move { group } => {
                    let group = parse(group.clone())?;
                    let keys = model.run(move |b| b.keys_covering_group(group)).await?;
                    if !model.presented(ticket) {
                        return Ok(AiResult::Done);
                    }
                    let mut agreed = MoveApproval::default();
                    agreed.add(group, &keys);
                    let agreed = Arc::new(agreed);
                    if keys.is_empty() {
                        return Ok(AiResult::Approved { approval: agreed });
                    }
                    approval = Some(agreed);
                    (
                        "ai-move",
                        i18n::t("ui-ai-move-title"),
                        i18n::tf("ui-ai-move-note", &[("keys", Arg::Str(approval::names(&keys)))]),
                        "ui-ai-move",
                    )
                }
                AiQuestion::Clear => ("ai-clear", i18n::t("ui-ai-clear-title"), i18n::t("ui-ai-clear-note"), "ui-ai-clear"),
                AiQuestion::InstallSkill { dir } => {
                    match model.install_skill(dir.clone(), false).await {
                        Ok(path) => {
                            model.present(ticket, |v| v.state.skill = Some(path));
                            return Ok(AiResult::Done);
                        }
                        Err(AppError::Exists { .. }) => {}
                        Err(e) => return Err(e),
                    }
                    (
                        "ai-overwrite",
                        i18n::t("ui-ai-overwrite-title"),
                        i18n::t("ui-ai-overwrite-note"),
                        "ui-ai-overwrite",
                    )
                }
            };
            if !model.presented(ticket) {
                return Ok(AiResult::Done);
            }
            Ok(AiResult::Ask {
                prompt: Arc::new(AiPrompt {
                    model,
                    ticket,
                    text: ConfirmText {
                        title,
                        message,
                        action: i18n::t(button),
                    },
                    identifier: identifier.into(),
                    grants,
                    approval,
                    pending: Mutex::new(Some((action, guard))),
                }),
            })
        })
    }
}
