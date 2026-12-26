//! Cloud operations run on the app runtime. Serialize account changes and bind
//! cached metadata to the exact vault session. Lock and sign-out invalidate
//! pending work and shut down the active socket before waiting on any requests.
//! Commit local changes under the same guard used by lock and root replacement.
//! The account_id key is required even when signed out (explicit null).
//! Record upload outcomes in memory before saving cloud.json. A dirty state
//! retries persistence independently of network activity and upload backoff.
//! The recovery reminder is local to this installation. Queue it by root at login and acknowledge only after presentation.
//! With a missing root, login for recovery lives only in memory until the vault opens.
//! Only encrypted restore files survive a password or recovery-word prompt.

mod presentation;
pub use presentation::*;
mod schedule;
#[cfg(test)]
mod tests;

use crate::app::{AppError, Core, Inspected, ModelId, app_error, failed};
use crate::backend::{BackendError, real::write_atomically};
use crate::errors::{cloud_error, error_text};
use crate::i18n::{self, Text};
use rokan_core::{
    cloud::{self, Api, CloudError, RemoteBackup, pair},
    vault::{
        backup::BackupError,
        open::{VaultError, random_uuid},
        recovery,
    },
};
use rokan_https::{Cancel, Client};
use schedule::Schedule;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Mutex as AsyncMutex, task::AbortHandle, time::Instant};
use uuid::Uuid;
use zeroize::Zeroizing;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn set_client_version(platform: String, version: String) {
    cloud::set_client(&platform, &version)
}

pub(crate) fn service(timeout: Duration) -> (Client, Cow<'static, str>) {
    let base = cloud::base_url();
    #[cfg(debug_assertions)]
    if let Some(port) = base.strip_prefix("http://127.0.0.1:").and_then(|s| s.parse().ok()) {
        return (Client::plain_local(port), "http://127.0.0.1".into());
    }
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    (Client::new(roots, timeout), base)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloudBusy {
    #[default]
    Idle,
    Uploading,
    Downloading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BackupNow {
    Uploaded,
    UpToDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CloudBackup {
    pub id: String,
    pub created: u64,
    pub device: String,
    pub size: u64,
    pub needs_old_words: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CloudUploadFailure {
    pub at: u64,
    pub too_large: bool,
    pub retry_number: Option<u8>,
    pub retry_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CloudSnapshot {
    pub status: CloudStatus,
    pub status_icon: Option<crate::icons::Icon>,
    pub welcome_seconds: Option<u64>,
    pub sidebar_alert: bool,
    pub sheet: Option<CloudSheet>,
    pub working: bool,
    pub finishing_login: bool,
    pub signing_out: bool,
    pub switch_failed: bool,
    pub problem: Option<String>,
    pub problem_action: Option<CloudAction>,
    pub last_action: Option<CloudAction>,
    pub account_error: Option<String>,
    pub restore_action: RestoreAction,
    pub history_disabled: bool,
    pub backup_disabled: bool,
    pub account_active: bool,
    pub last_backup: String,
    pub retry_note: Option<String>,
    pub timed_out: bool,
    pub show_wait_note: bool,
    pub just_signed_in: bool,
    pub show_recovery_reminder: bool,
    pub up_to_date: bool,
    pub lost_account: bool,
    pub can_add_device: bool,
    pub can_open_sheet: bool,
    pub restore_after_login: bool,
    pub signed_in: Option<String>,
    pub recovery_reminder: Option<String>,
    pub expired: bool,
    pub upgrade_required: bool,
    pub quota_retry_at: Option<u64>,
    pub failure_streak: u8,
    pub failure_code: Option<String>,
    pub login_expires_at: Option<u64>,
    pub other_data: bool,
    pub auto: bool,
    pub last_success: Option<u64>,
    pub last_error: Option<String>,
    pub upload_failure: Option<CloudUploadFailure>,
    pub busy: CloudBusy,
    pub backups: Vec<CloudBackup>,
    pub other_vaults: Vec<CloudBackup>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    account_id: Option<String>,
    space_id: Option<String>,
    #[serde(default)]
    expired: bool,
    upgrade_paused: Option<String>,
    quota_retry_at: Option<u64>,
    retry_after: Option<u64>,
    #[serde(default)]
    recovery_reminded: bool,
    recovery_root: Option<String>,
    signed_in: Option<String>,
    session_hash: Option<[u8; 32]>,
    auto: bool,
    last_error: Option<String>,
    #[serde(flatten)]
    schedule: Schedule,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            account_id: None,
            space_id: None,
            expired: false,
            upgrade_paused: None,
            quota_retry_at: None,
            retry_after: None,
            recovery_reminded: false,
            recovery_root: None,
            signed_in: None,
            session_hash: None,
            auto: true,
            last_error: None,
            schedule: Schedule::default(),
        }
    }
}

impl Saved {
    fn active(&self) -> bool {
        self.signed_in.is_some() && !self.expired
    }

    fn signed_out(self) -> Self {
        Self {
            upgrade_paused: self.upgrade_paused,
            auto: self.auto,
            recovery_reminded: self.recovery_reminded,
            recovery_root: self.recovery_root,
            ..Self::default()
        }
    }
}

struct Pending {
    url: Zeroizing<String>,
    state: String,
    verifier: Zeroizing<String>,
    expires: Instant,
    deadline: u64,
}

struct Download(PathBuf, Option<String>);
impl Drop for Download {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Default)]
struct State {
    ui: presentation::Presentation,
    published: Option<CloudSnapshot>,
    recovery_session: Option<Zeroizing<String>>,
    device_id: Option<Uuid>,
    dirty: bool,
    refresh_failed: bool,
    listed: bool,
    saved: Saved,
    pending: Option<Pending>,
    busy: CloudBusy,
    backups: Vec<RemoteBackup>,
    vault: Option<Uuid>,
    epoch: u64,
    active: u64,
    job: Option<AbortHandle>,
    cancel: Option<Arc<Cancel>>,
    download: Option<Download>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct CloudModel {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    client: Option<cloud::ClientId>,
    dir: Option<PathBuf>,
    serial: AsyncMutex<()>,
    state: Mutex<State>,
    #[cfg(test)]
    port: std::sync::atomic::AtomicU16,
}

struct Failure {
    id: &'static str,
    retry_after: u64,
}

impl From<&'static str> for Failure {
    fn from(id: &'static str) -> Self {
        Self { id, retry_after: 0 }
    }
}

impl From<CloudError> for Failure {
    fn from(e: CloudError) -> Self {
        let retry_after = match e {
            CloudError::TransferBusy { retry_after } | CloudError::Unavailable { retry_after } => retry_after,
            _ => 0,
        };
        Self {
            id: cloud_error(&e),
            retry_after,
        }
    }
}

impl Failure {
    fn message(self) -> AppError {
        app_error(&Text::new(self.id).arg("seconds", i18n::Arg::Str(self.retry_after.to_string())))
    }
}

fn error(id: &'static str) -> AppError {
    app_error(&Text::new(id))
}
fn locked() -> AppError {
    error("error-cloud-locked")
}
fn storage() -> AppError {
    error("error-cloud-storage")
}
fn invalid() -> AppError {
    error("error-cloud-login")
}

impl CloudModel {
    pub(crate) fn new(core: Arc<Core>) -> Self {
        Self::with_client(core, cloud::client())
    }

    fn with_client(core: Arc<Core>, client: Option<cloud::ClientId>) -> Self {
        let dir = core.backend.cloud_dir();
        Self {
            inner: Arc::new(Inner {
                core,
                client,
                dir,
                serial: AsyncMutex::default(),
                state: Mutex::default(),
                #[cfg(test)]
                port: Default::default(),
            }),
        }
    }

    pub(crate) async fn load_if_needed(&self) {
        if self.inner.state.lock().unwrap().device_id.is_none() {
            self.load().await;
        }
    }

    pub(crate) async fn load(&self) {
        let inner = &self.inner;
        let dir = inner.dir.clone();
        let id = tokio::task::spawn_blocking(move || match dir {
            Some(dir) => cloud::device_id(&dir).ok(),
            None => random_uuid().ok(),
        })
        .await
        .unwrap_or_default();
        {
            let mut state = inner.state.lock().unwrap();
            state.device_id = id;
            if state.recovery_session.take().is_some() {
                state.saved = state.saved.clone().signed_out();
                state.backups.clear();
            }
        }
        if let Some(dir) = &inner.dir {
            let path = dir.join("cloud.json");
            match inner.read_saved(path).await {
                Ok((mut saved, clear)) => {
                    let changed = saved.upgrade_paused.as_deref().is_some_and(|v| v != inner.version());
                    if changed {
                        saved.upgrade_paused = None;
                    }
                    if inner.bind(&mut saved).await.unwrap_or(false) || changed {
                        let _ = inner.save(saved).await;
                    } else {
                        inner.state.lock().unwrap().saved = saved;
                    }
                    if clear && inner.clear().await.is_err() {
                        inner.state.lock().unwrap().saved.last_error = Some("error-cloud-storage".into());
                    }
                }
                _ => {
                    inner.state.lock().unwrap().saved = Saved {
                        last_error: Some("error-cloud-storage".into()),
                        ..Saved::default()
                    };
                }
            }
        }
        inner.notify();
    }

    pub(crate) fn download_device(&self, path: &str) -> Option<String> {
        let state = self.inner.state.lock().unwrap();
        let download = state.download.as_ref()?;
        if download.0 == std::path::Path::new(path) { download.1.clone() } else { None }
    }

    pub(crate) fn discard_download(&self) {
        self.inner.state.lock().unwrap().download = None;
    }

    pub(crate) fn resume(&self) {
        self.inner.schedule();
        self.inner.notify();
    }
    pub(crate) fn stop(&self) {
        let mut state = self.inner.state.lock().unwrap();
        state.stop();
        state.clear_sheet();
    }

    pub(crate) async fn root_changed(&self) {
        self.stop();
        let mut saved = self.inner.saved();
        if saved.signed_in.is_some() {
            let _ = self.inner.bind(&mut saved).await;
            saved.schedule.pending_root = self.inner.core.root_id();
            saved.schedule.clear_read_error();
            let _ = self.inner.save(saved).await;
        }
        self.resume();
    }
}

impl State {
    fn stop(&mut self) {
        self.epoch += 1;
        if let Some(cancel) = self.cancel.take() {
            cancel.abort()
        }
        if let Some(job) = self.job.take() {
            job.abort()
        }
        self.download = None;
        self.busy = CloudBusy::Idle;
    }
}

impl Inner {
    fn version(&self) -> &str {
        self.client.as_ref().map_or("", |id| id.version.as_str())
    }

    async fn bind(&self, saved: &mut Saved) -> Result<bool, AppError> {
        let (Some(account), Some(space), Some(_)) = (&saved.account_id, &saved.space_id, self.core.root_id()) else {
            return Ok(false);
        };
        let vault = self.core.backend.cloud_vault().await.map_err(|e| failed(&e))?;
        let changed = saved.schedule.rebind(schedule::Target {
            account_id: account.clone(),
            space_id: space.clone(),
            vault_id: *vault.as_bytes(),
        });
        if changed {
            saved.last_error = None;
            saved.retry_after = None;
        }
        Ok(changed)
    }

    fn check(&self, epoch: u64) -> Result<(), AppError> {
        self.core.admit()?;
        if !self.core.cloud_ready() {
            return Err(failed(&BackendError::Unavailable));
        }
        if self.state.lock().unwrap().epoch != epoch || self.core.unlocked().is_none() {
            return Err(locked());
        }
        Ok(())
    }
    async fn run<T: Send + 'static, F: Future<Output = Result<T, AppError>> + Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(Arc<Self>) -> F + Send + 'static,
    ) -> Result<T, AppError> {
        let this = self.clone();
        let epoch = self.state.lock().unwrap().epoch;
        self.core.exec(async move { this.run_at(epoch, work).await }).await
    }

    async fn run_at<T, F: Future<Output = Result<T, AppError>>>(self: &Arc<Self>, epoch: u64, work: impl FnOnce(Arc<Self>) -> F) -> Result<T, AppError> {
        let _serial = self.serial.lock().await;
        self.check(epoch)?;
        self.state.lock().unwrap().active = epoch;
        let result = work(self.clone()).await;
        {
            let mut state = self.state.lock().unwrap();
            state.busy = CloudBusy::Idle;
            state.cancel = None;
            if state.epoch == epoch {
                self.update_timer(&mut state);
            }
        }
        self.notify();
        result
    }

    fn busy(self: &Arc<Self>, busy: CloudBusy) {
        self.state.lock().unwrap().busy = busy;
        self.notify();
    }

    fn saved(&self) -> Saved {
        self.state.lock().unwrap().saved.clone()
    }

    async fn save(&self, saved: Saved) -> Result<(), AppError> {
        {
            let mut state = self.state.lock().unwrap();
            state.saved = saved.clone();
            state.dirty = true;
        }
        if let Some(dir) = &self.dir
            && self.core.root_id().is_some()
        {
            let path = dir.join("cloud.json");
            let bytes = serde_json::to_vec(&saved).map_err(|_| storage())?;
            tokio::task::spawn_blocking(move || write_atomically(&path, &bytes))
                .await
                .map_err(|_| storage())?
                .map_err(|e| failed(&e))?;
        }
        self.state.lock().unwrap().dirty = false;
        Ok(())
    }

    fn api(&self, cancel: Arc<Cancel>) -> Result<Api, AppError> {
        let id = self.state.lock().unwrap().device_id.ok_or_else(storage)?;
        let api = |client: Client, base: &str| Ok(Api::new(client.cancellable(cancel), base, self.client.clone(), id));
        #[cfg(test)]
        {
            let port = self.port.load(std::sync::atomic::Ordering::Relaxed);
            assert_ne!(port, 0, "test requires a local server");
            api(Client::plain_local(port), "http://127.0.0.1")
        }
        #[cfg(not(test))]
        {
            let (client, base) = service(Duration::from_secs(600));
            api(client, &base)
        }
    }

    async fn read_saved(&self, path: PathBuf) -> Result<(Saved, bool), AppError> {
        let recovery = self.core.root_id().is_none();
        let (saved, clear) = tokio::task::spawn_blocking(move || {
            let file: serde_json::Value = match fs::read(path) {
                Ok(data) => serde_json::from_slice(&data).map_err(|_| storage())?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Saved::default(), false)),
                Err(_) => return Err(storage()),
            };
            let unbound = match file.get("account_id") {
                None => file.is_object(),
                Some(id) => !file["signed_in"].is_null() && id.as_str().is_none_or(|s| s.trim().is_empty()),
            };
            if recovery || unbound {
                let saved = Saved {
                    auto: file["auto"].as_bool().unwrap_or(true),
                    recovery_reminded: file["recovery_reminded"].as_bool().unwrap_or(false),
                    ..Saved::default()
                };
                return Ok((saved, !recovery));
            }
            Ok((serde_json::from_value::<Saved>(file).map_err(|_| storage())?, false))
        })
        .await
        .map_err(|_| storage())??;
        if saved.active() {
            let bytes = self.session().await?;
            if bytes.is_none() || bytes.as_ref().map(|b| <[u8; 32]>::from(Sha256::digest(&**b))) != saved.session_hash {
                return Ok((saved.signed_out(), true));
            }
        }
        Ok((saved, clear))
    }

    async fn session(&self) -> Result<Option<Zeroizing<Vec<u8>>>, AppError> {
        if self.core.root_id().is_none() {
            return Ok(self
                .state
                .lock()
                .unwrap()
                .recovery_session
                .as_ref()
                .map(|s| Zeroizing::new(s.as_bytes().to_vec())));
        }
        self.core.backend.cloud_session().await.map_err(|_| storage())
    }

    async fn save_session(&self, session: Option<Zeroizing<String>>) -> Result<(), AppError> {
        if self.core.root_id().is_none() {
            self.state.lock().unwrap().recovery_session = session;
            return Ok(());
        }
        self.core.backend.save_cloud_session(session).await.map_err(|_| storage())
    }

    async fn token(&self) -> Result<Zeroizing<String>, AppError> {
        let saved = self.saved();
        let hash = saved.session_hash.ok_or_else(|| error("error-cloud-unauthorized"))?;
        let bytes = self.session().await?.ok_or_else(storage)?;
        let token = Zeroizing::new(std::str::from_utf8(&bytes).map_err(|_| storage())?.to_owned());
        if <[u8; 32]>::from(Sha256::digest(token.as_bytes())) != hash {
            return Err(storage());
        }
        Ok(token)
    }

    async fn clear(&self) -> Result<(), AppError> {
        let saved = self.saved().signed_out();
        {
            let mut state = self.state.lock().unwrap();
            state.saved = saved.clone();
            state.refresh_failed = false;
            state.backups.clear();
            state.pending = None;
            state.download = None;
            if let Some(job) = state.job.take() {
                job.abort()
            }
        }
        let result = self.save_session(None).await;
        self.save(saved).await?;
        result
    }

    async fn request<T: Send + 'static>(&self, work: impl FnOnce(Api, &str) -> Result<T, CloudError> + Send + 'static) -> Result<T, Failure> {
        let epoch = self.active();
        let saved = self.saved();
        if !saved.active() {
            return Err("error-cloud-unauthorized".into());
        }
        let token = self.token().await.map_err(|_| "error-cloud-storage")?;
        let cancel = Arc::new(Cancel::default());
        self.state.lock().unwrap().cancel = Some(cancel.clone());
        self.check(epoch).map_err(|_| "error-cloud-locked")?;
        let api = self.api(cancel).map_err(|_| "error-cloud-storage")?;
        let result = tokio::task::spawn_blocking(move || work(api, &token))
            .await
            .map_err(|_| "error-cloud-network")?;
        self.check(epoch).map_err(|_| "error-cloud-locked")?;
        if let Err(e) = &result {
            let _guard = self.core.root_commit().await;
            self.check(epoch).map_err(|_| "error-cloud-locked")?;
            let mut saved = self.saved();
            match e {
                CloudError::Unauthorized => {
                    saved.expired = true;
                    saved.session_hash = None;
                    let mut state = self.state.lock().unwrap();
                    state.backups.clear();
                    state.download = None;
                }
                CloudError::UpgradeRequired => saved.upgrade_paused = Some(self.version().into()),
                CloudError::QuotaExceeded { retry_after } => saved.quota_retry_at = Some(now().saturating_add(retry_after.unwrap_or(3600))),
                _ => return result.map_err(Failure::from),
            }
            let persisted = self.save(saved).await;
            if matches!(e, CloudError::Unauthorized) {
                self.save_session(None).await.map_err(|_| "error-cloud-storage")?;
            }
            persisted.map_err(|_| "error-cloud-storage")?;
        }
        result.map_err(Failure::from)
    }
}

impl Inner {
    async fn begin_login(&self, ticket: u64, password: Option<Zeroizing<String>>) -> Result<String, AppError> {
        let _ops = self.core.ops.lock().await;
        let epoch = self.active();
        if self.core.root_id().is_some() {
            self.core.backend.derive_root(password.unwrap_or_default()).await.map_err(|e| failed(&e))?;
        }
        let (state, verifier) = cloud::login_secrets().map_err(|_| invalid())?;
        let lang = match i18n::current().as_str() {
            "zh-Hans" => "&lang=zh",
            "en" => "&lang=en",
            "ja" => "&lang=ja",
            "ko" => "&lang=ko",
            "ru" => "&lang=ru",
            _ => "",
        };
        let url = format!(
            "{}/login?client=desktop&state={state}&challenge={}{lang}",
            cloud::base_url(),
            cloud::challenge(&verifier)
        );
        let _guard = self.core.root_commit().await;
        self.check(epoch)?;
        let mut slot = self.state.lock().unwrap();
        if slot.ui.ticket != ticket {
            return Err(invalid());
        }
        slot.pending = Some(Pending {
            url: Zeroizing::new(url.clone()),
            state,
            verifier,
            deadline: now() + 600,
            expires: Instant::now() + Duration::from_secs(600),
        });
        Ok(url)
    }

    fn parse_callback(url: &str) -> Result<(&str, Zeroizing<String>), AppError> {
        let mut code = None;
        let mut state = None;
        for part in url.strip_prefix("rokan://auth?").ok_or_else(invalid)?.split('&') {
            let (k, v) = part.split_once('=').ok_or_else(invalid)?;
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
                return Err(invalid());
            }
            match k {
                "code" if code.is_none() => code = Some(Zeroizing::new(v.to_owned())),
                "state" if state.is_none() => state = Some(v),
                _ => return Err(invalid()),
            }
        }
        let code = code.ok_or_else(invalid)?;
        Ok((state.ok_or_else(invalid)?, code))
    }

    async fn finish_login(self: &Arc<Self>, pending: Pending, code: Zeroizing<String>) -> Result<(), AppError> {
        let epoch = self.active();
        let cancel = Arc::new(Cancel::default());
        self.state.lock().unwrap().cancel = Some(cancel.clone());
        self.check(epoch)?;
        let api = self.api(cancel)?;
        let result = tokio::task::spawn_blocking(move || {
            let token = Zeroizing::new(api.desktop_token(&code, &pending.verifier, &cloud::device_name())?);
            let account = api.me(&token)?;
            Ok::<_, CloudError>((token, account))
        })
        .await
        .map_err(|_| invalid())?;
        let _guard = self.core.root_commit().await;
        self.check(epoch)?;
        let (token, account) = result.map_err(remote)?;
        let session_hash = Some(Sha256::digest(token.as_bytes()).into());
        self.save_session(Some(token)).await?;
        let old = self.saved();
        let mut saved = if old.account_id.as_ref() == Some(&account.id) {
            old
        } else {
            old.signed_out()
        };
        let space = cloud::personal_space(&account).map(str::to_owned);
        if saved.space_id != space {
            saved.schedule = Schedule::default();
            saved.last_error = None;
            saved.quota_retry_at = None;
        }
        saved.space_id = space;
        saved.account_id = Some(account.id);
        saved.signed_in = Some(account.email);
        saved.session_hash = session_hash;
        saved.expired = false;
        let root = self.core.root_id();
        if saved.recovery_root != root {
            saved.recovery_reminded = false;
            saved.recovery_root = root;
        }
        let _ = self.bind(&mut saved).await;
        if let Err(e) = self.save(saved).await {
            let _ = self.clear().await;
            return Err(e);
        }
        {
            let mut state = self.state.lock().unwrap();
            state.refresh_failed = false;
            state.listed = false;
            state.backups.clear();
            state.download = None;
        }
        self.schedule();
        Ok(())
    }

    fn active(&self) -> u64 {
        self.state.lock().unwrap().active
    }

    async fn invalidate_upload(&self, mut saved: Saved) {
        saved.schedule.upload_id = None;
        saved.schedule.uploaded = None;
        let _ = self.save(saved).await;
    }

    async fn install_list(&self, backups: Vec<RemoteBackup>, vault: Option<Uuid>) -> Result<(), AppError> {
        let _guard = self.core.root_commit().await;
        self.check(self.active())?;
        let saved = self.saved();
        let missing = saved.schedule.upload_id.as_ref().is_some_and(|id| !backups.iter().any(|b| b.id == *id));
        {
            let mut state = self.state.lock().unwrap();
            state.backups = backups;
            state.vault = vault;
            state.refresh_failed = false;
            state.listed = true;
        }
        if missing {
            self.invalidate_upload(saved).await;
        }
        Ok(())
    }

    async fn scoped<T: Send + 'static>(&self, work: impl Fn(Api, &str, &str) -> Result<T, CloudError> + Send + Sync + 'static) -> Result<T, Failure> {
        let work = Arc::new(work);
        let attempt = |space: String| {
            let work = work.clone();
            self.request(move |api, t| work(api, t, &space))
        };
        let old = self.saved().space_id;
        if let Some(space) = old.clone() {
            match attempt(space).await {
                Err(e) if e.id == "error-cloud-not-found" => {}
                result => return result,
            }
        }
        let account = self.request(|api, t| api.me(t)).await?;
        let space = cloud::personal_space(&account).map(str::to_owned);
        {
            let _guard = self.core.root_commit().await;
            self.check(self.active()).map_err(|_| "error-cloud-locked")?;
            let mut saved = self.saved();
            if saved.account_id.as_ref() != Some(&account.id) {
                return Err("error-cloud-format".into());
            }
            if old == space {
                return Err("error-cloud-not-found".into());
            }
            saved.space_id = space.clone();
            saved.quota_retry_at = None;
            saved.signed_in = Some(account.email);
            if space.is_some() {
                self.bind(&mut saved).await.map_err(|_| "error-cloud-storage")?;
            } else {
                saved.schedule = Schedule::default();
            }
            self.state.lock().unwrap().backups.clear();
            self.save(saved).await.map_err(|_| "error-cloud-storage")?;
        }
        attempt(space.ok_or("error-cloud-not-found")?).await
    }

    async fn item<T: Send + 'static>(&self, work: impl FnOnce(Api, &str, &str) -> Result<T, CloudError> + Send + 'static) -> Result<T, AppError> {
        let space = self.saved().space_id.ok_or_else(|| error("error-cloud-backup-missing"))?;
        self.request(move |api, t| work(api, t, &space)).await.map_err(|e| {
            if e.id == "error-cloud-not-found" {
                error("error-cloud-backup-missing")
            } else {
                e.message()
            }
        })
    }

    async fn refresh(&self) -> Result<(), AppError> {
        let vault = if self.core.root_id().is_some() {
            Some(self.core.backend.cloud_vault().await.map_err(|e| failed(&e))?)
        } else {
            None
        };
        let backups = self.scoped(|api, t, space| api.list_backups(t, space)).await.map_err(Failure::message)?;
        self.install_list(backups, vault).await
    }

    async fn backup(self: &Arc<Self>, auto: bool) -> Result<BackupNow, AppError> {
        let epoch = self.active();
        let mut saved = self.saved();
        if !saved.active() {
            return Err(error("error-cloud-unauthorized"));
        }
        if self.bind(&mut saved).await? || self.state.lock().unwrap().dirty {
            let _guard = self.core.root_commit().await;
            self.check(epoch)?;
            let _ = self.save(saved.clone()).await;
        }
        if auto && (self.core.restore_pending() || saved.upgrade_paused.is_some() || saved.quota_retry_at.is_some_and(|at| now() < at)) {
            return Ok(BackupNow::UpToDate);
        }
        if auto && ((!saved.auto && saved.schedule.pending_root.is_none()) || now() < saved.schedule.read_retry_at) {
            return Ok(BackupNow::UpToDate);
        }
        let prefs = self.core.settings.portable_prefs();
        let hash = match self.core.backend.cloud_fingerprint(prefs.clone(), auto).await {
            Ok(hash) => hash,
            Err(e) => {
                let _guard = self.core.root_commit().await;
                self.check(epoch)?;
                saved.schedule.read_retry_at = now() + 3600;
                saved.schedule.read_failures = saved.schedule.read_failures.saturating_add(1).min(4);
                let id = error_text(&e).id;
                saved.schedule.read_error = Some(id.into());
                if auto {
                    saved.schedule.auto_failure(id);
                }
                self.save(saved).await?;
                return Err(failed(&e));
            }
        };
        let hash = {
            let _guard = self.core.root_commit().await;
            self.check(epoch)?;
            if saved.schedule.read_failures != 0 {
                if saved.last_error.is_none() && (hash.is_none() || hash == saved.schedule.uploaded) {
                    saved.schedule.failure_streak = 0;
                    saved.schedule.failure_code = None;
                }
                saved.schedule.clear_read_error();
                let _ = self.save(saved.clone()).await;
            }
            let Some(hash) = hash else {
                return Ok(BackupNow::UpToDate);
            };
            if auto && !saved.schedule.due(hash, now()) {
                self.state.lock().unwrap().saved.schedule = saved.schedule;
                return Ok(BackupNow::UpToDate);
            }
            hash
        };
        if !auto && saved.schedule.uploaded == Some(hash) && saved.schedule.upload_id.is_some() {
            self.refresh().await?;
            saved = self.saved();
            if saved.schedule.uploaded == Some(hash) {
                return Ok(BackupNow::UpToDate);
            }
        }
        self.busy(CloudBusy::Uploading);
        let exported = {
            let _guard = self.core.root_commit().await;
            self.check(epoch)?;
            if auto && self.core.restore_pending() {
                return Ok(BackupNow::UpToDate);
            }
            self.core.backend.cloud_export(prefs, Some(hash), auto).await
        };
        let result = match exported {
            Ok(Some(file)) => {
                let core = self.core.clone();
                match self
                    .scoped(move |api, token, space| {
                        if auto && core.restore_pending() {
                            return Ok(None);
                        }
                        api.upload(token, space, &cloud::device_name(), &file).map(Some)
                    })
                    .await
                {
                    Ok(None) => return Ok(BackupNow::UpToDate),
                    Ok(Some(record)) => Ok(record),
                    Err(e) => Err(e),
                }
            }
            Ok(None) => Err("error-cloud-changed".into()),
            Err(BackendError::Vault(VaultError::Backup(BackupError::TooLarge))) => Err("error-cloud-too-large".into()),
            Err(e) => Err(error_text(&e).id.into()),
        };
        {
            let _guard = self.core.root_commit().await;
            self.check(epoch)?;
            self.state.lock().unwrap().refresh_failed = false;
            saved = self.saved();
            match result {
                Ok(record) => {
                    saved.quota_retry_at = None;
                    saved.schedule.success(hash, now(), record.id);
                    saved.last_error = None;
                    saved.retry_after = None;
                    let _ = self.save(saved).await;
                }
                Err(e) => {
                    if !saved.expired && e.id != "error-cloud-upgrade" {
                        if auto {
                            saved.schedule.auto_failure(e.id);
                        }
                        saved.schedule.failure(hash, now(), e.id == "error-cloud-too-large", e.retry_after);
                        if e.id == "error-cloud-quota"
                            && let Some(at) = saved.quota_retry_at
                        {
                            saved.schedule.retry_at = at;
                        }
                        saved.last_error = Some(e.id.into());
                        saved.retry_after = Some(e.retry_after);
                        let _ = self.save(saved).await;
                    }
                    return Err(e.message());
                }
            }
        }
        if self.refresh().await.is_err() {
            let mut state = self.state.lock().unwrap();
            if state.epoch == epoch && state.saved.signed_in.is_some() {
                state.refresh_failed = true
            }
        }
        Ok(BackupNow::Uploaded)
    }
}

fn now() -> u64 {
    crate::monitor::now() / 1000
}
fn remote(e: CloudError) -> AppError {
    Failure::from(e).message()
}

impl Inner {
    fn snapshot(&self, state: &State) -> CloudSnapshot {
        let inner = self;
        let ui = &state.ui;
        let unlocked = self.core.unlocked().is_some();
        let can_open_sheet = unlocked && !ui.working && !ui.signing_out;
        let saved = &state.saved;
        let problem = if ui.sheet.is_some() { &ui.sheet_problem } else { &ui.account_problem };
        let last_id = saved
            .last_error
            .as_deref()
            .filter(|_| unlocked && !state.dirty && saved.schedule.read_error.is_none());
        let mut view = CloudSnapshot {
            status: CloudStatus::Never,
            sidebar_alert: false,
            sheet: ui.sheet.clone(),
            working: ui.working,
            finishing_login: ui.finishing_login,
            signing_out: ui.signing_out,
            switch_failed: ui.switch_failed,
            problem: problem.as_ref().map(ToString::to_string),
            problem_action: problem.as_ref().filter(|_| unlocked).and_then(AppError::cloud_action),
            last_action: last_id.and_then(CloudAction::for_error),
            account_error: None,
            restore_action: RestoreAction::Choose,
            backup_disabled: false,
            history_disabled: false,
            account_active: false,
            status_icon: None,
            welcome_seconds: state.listed.then_some(5),
            last_backup: String::new(),
            retry_note: None,
            timed_out: ui.timed_out,
            show_wait_note: state.pending.is_some() && ui.sheet_problem.is_none(),
            just_signed_in: ui.just_signed_in,
            show_recovery_reminder: ui.show_reminder && !self.core.restore_pending(),
            up_to_date: ui.up_to_date,
            lost_account: unlocked && ui.lost_account && saved.signed_in.is_none() && !ui.signing_out,
            can_open_sheet,
            can_add_device: can_open_sheet && state.busy == CloudBusy::Idle,
            restore_after_login: ui.restore_after_login,
            signed_in: saved.signed_in.clone(),
            recovery_reminder: None,
            expired: saved.expired,
            upgrade_required: saved.upgrade_paused.is_some(),
            quota_retry_at: saved.quota_retry_at.filter(|at| *at > now()),
            failure_streak: saved.schedule.failure_streak,
            failure_code: saved.schedule.failure_code.clone(),
            login_expires_at: state.pending.as_ref().map(|p| p.deadline),
            other_data: false,
            auto: ui.pending_auto.unwrap_or(saved.auto),
            last_success: saved.schedule.last_success,
            last_error: if state.dirty {
                Some(i18n::t("error-cloud-storage"))
            } else if let Some(id) = &saved.schedule.read_error {
                Some(i18n::t(id))
            } else if state.refresh_failed && saved.last_error.is_none() {
                Some(i18n::t("error-cloud-refresh"))
            } else {
                saved
                    .last_error
                    .as_deref()
                    .map(|id| i18n::tf(id, &[("seconds", i18n::Arg::Str(saved.retry_after.unwrap_or_default().to_string()))]))
            },
            upload_failure: None,
            busy: state.busy,
            backups: vec![],
            other_vaults: vec![],
        };
        if inner.core.unlocked().is_none() {
            view.expired = false;
            view.upgrade_required = false;
            view.quota_retry_at = None;
            view.failure_streak = 0;
            view.failure_code = None;
            view.login_expires_at = None;
            view.signed_in = None;
            view.last_error = None;
            view.last_success = None;
            view.sheet = None;
            view.problem = None;
            view.show_recovery_reminder = false;
            view.show_wait_note = false;
            view.derive_status();
            return view;
        }
        if saved.active() && !saved.recovery_reminded && !inner.core.restore_pending() {
            view.recovery_reminder = inner
                .core
                .root_id()
                .filter(|root| saved.recovery_root.as_ref() == Some(root) && !inner.core.settings.recovery_saved(root));
        }
        if !state.dirty && saved.schedule.read_error.is_some() {
            view.upload_failure = Some(CloudUploadFailure {
                at: saved.schedule.read_retry_at.saturating_sub(3600),
                too_large: false,
                retry_number: ((saved.auto || saved.schedule.pending_root.is_some()) && saved.schedule.read_failures <= 3)
                    .then_some(saved.schedule.read_failures),
                retry_at: saved.schedule.read_retry_at,
            });
        } else if !state.dirty && saved.last_error.is_some() {
            view.upload_failure = saved.schedule.failed_at.map(|at| CloudUploadFailure {
                at,
                too_large: saved.last_error.as_deref() == Some("error-cloud-too-large"),
                retry_number: ((saved.auto || saved.schedule.pending_root.is_some()) && saved.schedule.failures <= 3).then_some(saved.schedule.failures),
                retry_at: saved.schedule.retry_at,
            });
        }
        let root = inner.core.root_id();
        for b in &state.backups {
            let rows = if state.vault == Some(b.vault_id) {
                &mut view.backups
            } else {
                &mut view.other_vaults
            };
            rows.push(CloudBackup {
                id: b.id.clone(),
                created: b.created,
                device: b.device.clone(),
                size: b.size,
                needs_old_words: root.as_ref() != Some(&crate::app::hex(b.root_key_id)),
            });
        }
        view.other_data = !view.other_vaults.is_empty();
        view.derive_status();
        if view.sheet.is_none()
            && let Some(e) = view.problem.as_ref().or(view.last_error.as_ref())
            && (!view.expired || view.problem.is_some())
            && (view.upload_failure.is_none() || Some(e) != view.last_error.as_ref())
            && !(view.upgrade_required && view.problem_action.or(view.last_action) == Some(CloudAction::CheckUpdate))
            && !(view.quota_retry_at.is_some() && last_id == Some("error-cloud-quota") && Some(e) == view.last_error.as_ref())
        {
            view.account_error = Some(e.clone());
        }
        view
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl CloudModel {
    pub fn snapshot(&self) -> CloudSnapshot {
        self.inner.snapshot(&self.inner.state.lock().unwrap())
    }
}

impl CloudModel {
    pub(crate) fn with_account(&self, start: impl FnOnce() -> bool) -> bool {
        let s = self.inner.state.lock().unwrap();
        !s.ui.signing_out && s.saved.active() && start()
    }

    pub(crate) fn publish(&self) {
        self.inner.notify();
    }

    pub(crate) fn restore_path(&self) -> Option<String> {
        let state = self.inner.state.lock().unwrap();
        self.inner.core.unlocked()?;
        state.download.as_ref()?.0.to_str().map(str::to_owned)
    }

    pub(crate) async fn restore(&self, id: String) -> Result<Inspected, AppError> {
        self.inner
            .run(|this| async move {
                this.state.lock().unwrap().download = None;
                this.busy(CloudBusy::Downloading);
                let device = this.state.lock().unwrap().backups.iter().find(|b| b.id == id).map(|b| b.device.clone());
                let file = this.item(move |api, t, space| api.download(t, space, &id)).await?;
                let name = random_uuid().map_err(|e| failed(&BackendError::Vault(e)))?;
                let path = std::env::temp_dir().join(format!("{name}.rokanbackup"));
                let temp = tokio::task::spawn_blocking(move || {
                    write_atomically(&path, &file).map_err(|e| failed(&e))?;
                    Ok::<_, AppError>(Download(path, device))
                })
                .await
                .map_err(|_| storage())??;
                this.check(this.active())?;
                let path = temp.0.to_string_lossy().into_owned();
                {
                    let mut state = this.state.lock().unwrap();
                    if state.active != state.epoch {
                        return Err(locked());
                    }
                    state.download = Some(temp);
                }
                let result = this.core.inspect_backup(path, None, None).await;
                this.check(this.active())?;
                if result.is_err() {
                    this.state.lock().unwrap().download = None;
                }
                result
            })
            .await
    }

    pub(crate) async fn claim(&self, code: Zeroizing<String>) -> Result<Zeroizing<String>, AppError> {
        fn pairing_error(failure: Failure) -> AppError {
            match failure.id {
                "error-cloud-format" | "error-cloud-not-found" | "error-cloud-invalid-pairing" => error("ui-cloud-invalid-pair"),
                _ => failure.message(),
            }
        }
        self.inner
            .run(|this| async move {
                let (id, secret) = pair::parse_code(&code).map_err(|e| pairing_error(e.into()))?;
                let secret = Zeroizing::new(secret);
                let blob = this.request(move |api, t| api.claim_pairing(t, &id)).await.map_err(pairing_error)?;
                let (_, root) = pair::open(&secret, &blob).map_err(|e| pairing_error(e.into()))?;
                this.check(this.active())?;
                Ok(Zeroizing::new(recovery::words(&root).as_str().to_owned()))
            })
            .await
    }
}

impl Inner {
    async fn acknowledge(&self, root: String) -> Result<(), AppError> {
        let _guard = self.core.root_commit().await;
        self.check(self.active())?;
        let mut saved = self.saved();
        if saved.recovery_root.as_ref() == Some(&root) && self.core.root_id().as_ref() == Some(&root) && !self.core.restore_pending() {
            saved.recovery_reminded = true;
            self.save(saved).await?;
        }
        Ok(())
    }
    async fn sign_out(&self) -> Result<(), AppError> {
        let token = self.token().await.ok();
        {
            let _guard = self.core.root_commit().await;
            self.check(self.active())?;
            self.clear().await?;
        }
        if let Some(token) = token {
            let api = self.api(Arc::default())?;
            let _ = tokio::task::spawn_blocking(move || api.logout(&token)).await;
        }
        Ok(())
    }
    async fn set_auto(self: &Arc<Self>, on: bool) -> Result<(), AppError> {
        let _guard = self.core.root_commit().await;
        self.check(self.active())?;
        let mut saved = self.saved();
        let previous = saved.auto;
        saved.auto = on;
        if let Err(error) = self.save(saved).await {
            self.state.lock().unwrap().saved.auto = previous;
            return Err(error);
        }
        self.schedule();
        Ok(())
    }
    async fn delete(&self, id: String) -> Result<(), AppError> {
        let key = id.clone();
        self.item(move |api, t, space| api.delete_backup(t, space, &key)).await?;
        let _guard = self.core.root_commit().await;
        self.check(self.active())?;
        self.state.lock().unwrap().backups.retain(|b| b.id != id);
        let saved = self.saved();
        if saved.schedule.upload_id.as_ref() == Some(&id) {
            self.invalidate_upload(saved).await;
        }
        Ok(())
    }
    async fn add_device(&self, password: Zeroizing<String>) -> Result<String, AppError> {
        let (secret, blob) = {
            let _ops = self.core.ops.lock().await;
            let vault = self.core.backend.cloud_vault().await.map_err(|e| failed(&e))?;
            let root = self.core.backend.derive_root(password).await.map_err(|e| failed(&e))?;
            self.check(self.active())?;
            pair::seal(&root, vault)
        };
        let id = self.request(move |api, t| api.create_pairing(t, &blob)).await.map_err(Failure::message)?;
        Ok(pair::format_code(&id.id, &secret))
    }
}
