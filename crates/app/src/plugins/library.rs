//! The plugins of this computer: themes and quick commands, whole packages under `local/<official|file>/<id>.tar.gz`.
//! Every start reads and checks them again. One that is no longer a valid package of its id stays listed without a
//! bundle, so it can be removed. An id has one package here. The official one stands before one from a file, and only an
//! interrupted installation leaves both. A chosen file never takes the id of an official plugin.
//! `check` renews the catalog, at most once a day unless forced. What it offers then is for every page that lists plugins,
//! so it tells them; `version` is another number once the offered ones changed. `Checked::available` is false in a build without a
//! catalog, where it does nothing.
//! `merge` says which package stands for an id. Offered is the newest one that this version of Rokan can run, the
//! embedded one rather than the same version from the catalog. An installed one stays in use whatever is offered.
//! The settings hold what the installed ones add, `load` hands it to them at the start, before the vault opens, so the
//! locked window has its theme. Files change first and the settings after them, under `turn`.

use super::catalog::{Catalog, KEY};
use super::errors::fault;
use super::official::{Bundle, embedded};
use crate::app::{AppError, Core, ModelId, failed};
use crate::i18n::current;
use crate::sessions::Sessions;
use crate::settings::{self, Written};
use crate::update::now;
use rokan_core::collect::plugins::{PluginFault, PluginSource, PluginUnsupported};
use rokan_core::collect::{AGENT_VERSION, newer};
use rokan_plugin_core::manifest::plugin_id;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

pub(super) const ARCHIVE: &str = ".tar.gz";
const DAY: i64 = 86_400;

#[derive(Clone, Debug)]
pub(crate) struct LocalPlugin {
    pub id: String,
    pub source: PluginSource,
    pub bundle: Option<Arc<Bundle>>,
}

pub(crate) struct Library {
    core: Arc<Core>,
    sessions: Arc<Sessions>,
    turn: AsyncMutex<()>,
    state: Mutex<State>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Checked {
    pub available: bool,
    pub at: Option<i64>,
    pub busy: bool,
    pub failed: bool,
}

#[derive(Default)]
struct State {
    key: [u8; 32],
    catalog: Catalog,
    checking: bool,
    failed: bool,
    version: u64,
    offered: Vec<Arc<Bundle>>,
    installed: Vec<LocalPlugin>,
}

impl State {
    fn sort(&mut self, local: Vec<LocalPlugin>) {
        (self.offered, self.installed) = merge(embedded(), &self.catalog.packages, local, AGENT_VERSION);
    }

    fn usable(&self) -> Vec<Arc<Bundle>> {
        self.installed.iter().filter_map(|p| p.bundle.clone()).collect()
    }
}

impl Library {
    pub(crate) fn installed(&self) -> Vec<LocalPlugin> {
        self.state.lock().unwrap().installed.clone()
    }

    pub(crate) fn admit_file(&self, b: &Bundle) -> Result<(), PluginFault> {
        let m = &b.package.manifest;
        let state = self.state.lock().unwrap();
        let installed = state.installed.iter().find(|p| p.id == m.id);
        if state.offered.iter().any(|o| o.package.manifest.id == m.id) || installed.is_some_and(|p| p.source == PluginSource::Official) {
            return Err(PluginFault::Official);
        }
        if newer(&m.agent, AGENT_VERSION) {
            let reason = PluginUnsupported::AgentVersion { needs: m.agent.clone() };
            return Err(PluginFault::Unsupported { reason });
        }
        match installed.and_then(|p| p.bundle.as_ref()).map(|old| &old.package.manifest.version) {
            Some(old) if newer(old, &m.version) => Err(PluginFault::Older { installed: old.clone() }),
            _ => Ok(()),
        }
    }

    pub(crate) async fn install(self: &Arc<Self>, b: Arc<Bundle>) -> Result<(), AppError> {
        let library = self.clone();
        self.core
            .exec(async move {
                let _turn = library.turn.lock().await;
                let _working = library.core.busy.start();
                let m = &b.package.manifest;
                if b.origin == PluginSource::File {
                    library.admit_file(&b).map_err(|f| AppError::Failed {
                        message: fault(&f, &m.id, Some(m), &current()).message,
                    })?;
                }
                library.save(b.origin, &m.id, Some(b.bytes.to_vec())).await?;
                let replaced = {
                    let installed = &mut library.state.lock().unwrap().installed;
                    let at = installed.partition_point(|p| p.id < m.id);
                    let old = installed.get(at).filter(|p| p.id == m.id).map(|p| p.source);
                    let new = LocalPlugin {
                        id: m.id.clone(),
                        source: b.origin,
                        bundle: Some(b.clone()),
                    };
                    installed.splice(at..at + usize::from(old.is_some()), [new]);
                    old.filter(|source| *source != b.origin)
                };
                library.publish(None);
                match replaced {
                    Some(source) => library.save(source, &m.id, None).await,
                    None => Ok(()),
                }
            })
            .await
    }

    pub(crate) async fn remove(self: &Arc<Self>, id: &str) -> Result<(), AppError> {
        let (library, id) = (self.clone(), id.to_owned());
        self.core
            .exec(async move {
                let _turn = library.turn.lock().await;
                let _working = library.core.busy.start();
                if !library.installed().iter().any(|p| p.id == id) {
                    return Ok(());
                }
                for source in [PluginSource::File, PluginSource::Official] {
                    library.save(source, &id, None).await?;
                }
                library.state.lock().unwrap().installed.retain(|p| p.id != id);
                match library.publish(Some(&id)) {
                    Some(written) => settings::wait(written).await,
                    None => Ok(()),
                }
            })
            .await
    }

    pub(crate) fn checked(&self) -> Checked {
        let state = self.state.lock().unwrap();
        Checked {
            available: state.key != [0; 32],
            at: state.catalog.checked,
            busy: state.checking,
            failed: state.failed,
        }
    }

    pub(crate) async fn check(self: &Arc<Self>, force: bool) {
        let now = now();
        if self.core.admit().is_err() {
            return;
        }
        let (held, key) = {
            let mut state = self.state.lock().unwrap();
            let fresh = state.catalog.checked.is_some_and(|at| (0..DAY).contains(&(now - at)));
            if state.key == [0; 32] || state.checking || fresh && !force {
                return;
            }
            state.checking = true;
            (state.catalog.clone(), state.key)
        };
        self.core.notify(ModelId::Plugins);
        let library = self.clone();
        let work = self.core.spawn(async move {
            let found = held.renew(&*library.core.backend, &key, now).await;
            let mut state = library.state.lock().unwrap();
            state.checking = false;
            state.failed = found.is_err();
            match found {
                Ok(catalog) => {
                    state.catalog = catalog;
                    let local = std::mem::take(&mut state.installed);
                    state.sort(local);
                    state.version += 1;
                }
                Err(reason) => log::warn!(target: "plugins", "catalog check failed: {reason}"),
            }
            drop(state);
            library.core.notify_many(&[ModelId::Plugins, ModelId::Manage]);
        });
        let _ = work.await;
    }

    async fn save(&self, source: PluginSource, id: &str, bytes: Option<Vec<u8>>) -> Result<(), AppError> {
        let name = format!("{}{id}{ARCHIVE}", dir(source));
        self.core.backend.save_plugin_file(name, bytes).await.map_err(|e| failed(&e))
    }

    fn publish(&self, removed: Option<&str>) -> Option<Written> {
        let plugins = self.state.lock().unwrap().usable();
        let written = self.core.settings.use_plugins(plugins, removed);
        self.core.notify(ModelId::Settings);
        self.sessions.repaint();
        written
    }
}

impl Library {
    pub(crate) fn new(core: Arc<Core>, sessions: Arc<Sessions>) -> Self {
        Self {
            core,
            sessions,
            turn: AsyncMutex::default(),
            state: Mutex::new(State { key: KEY, ..State::default() }),
        }
    }

    pub(crate) fn version(&self) -> u64 {
        self.state.lock().unwrap().version
    }

    pub(crate) fn package(&self, sha256: &str) -> Option<Arc<Bundle>> {
        let state = self.state.lock().unwrap();
        let installed = state.installed.iter().filter_map(|p| p.bundle.as_ref());
        let mut all = embedded().iter().chain(&state.catalog.packages).chain(installed);
        all.find(|b| b.sha256 == sha256).cloned()
    }

    pub(crate) fn offered(&self) -> Vec<Arc<Bundle>> {
        self.state.lock().unwrap().offered.clone()
    }

    #[cfg(feature = "mock")]
    pub(crate) fn sample(&self, packages: Vec<Arc<Bundle>>, at: i64, failed: bool) {
        let mut state = self.state.lock().unwrap();
        (state.key, state.failed) = ([1; 32], failed);
        (state.catalog.packages, state.catalog.checked) = (packages, Some(at));
        let local = std::mem::take(&mut state.installed);
        state.sort(local);
        state.version += 1;
        drop(state);
        self.core.notify_many(&[ModelId::Plugins, ModelId::Manage]);
    }

    #[cfg(test)]
    pub(super) async fn trust(&self, key: [u8; 32]) {
        self.state.lock().unwrap().key = key;
        self.load().await;
    }

    pub(crate) async fn load(&self) -> Vec<Arc<Bundle>> {
        let _turn = self.turn.lock().await;
        let files = self.core.backend.plugin_files().await.unwrap_or_else(|_| {
            log::error!(target: "plugins", "the plugin files could not be read");
            Vec::new()
        });
        let mut state = self.state.lock().unwrap();
        state.catalog = Catalog::read(&files, &state.key);
        state.sort(files.into_iter().filter_map(|(name, bytes)| local(&name, bytes)).collect());
        state.usable()
    }
}

fn dir(source: PluginSource) -> &'static str {
    match source {
        PluginSource::Official => "local/official/",
        PluginSource::File => "local/file/",
    }
}

fn local(name: &str, bytes: Vec<u8>) -> Option<LocalPlugin> {
    let (source, id) = [PluginSource::Official, PluginSource::File]
        .into_iter()
        .find_map(|source| Some((source, name.strip_prefix(dir(source))?.strip_suffix(ARCHIVE)?)))?;
    let whole = |b: &Arc<Bundle>| b.package.manifest.id == id && b.package.manifest.is_local();
    plugin_id(id).then(|| LocalPlugin {
        id: id.to_owned(),
        source,
        bundle: Bundle::read(bytes, source).ok().filter(whole),
    })
}

fn merge(embedded: &[Arc<Bundle>], catalog: &[Arc<Bundle>], local: Vec<LocalPlugin>, agent: &str) -> (Vec<Arc<Bundle>>, Vec<LocalPlugin>) {
    let mut offered: BTreeMap<&str, &Arc<Bundle>> = BTreeMap::new();
    for b in embedded.iter().chain(catalog).filter(|b| !newer(&b.package.manifest.agent, agent)) {
        let m = &b.package.manifest;
        let best = offered.entry(&m.id).or_insert(b);
        if newer(&m.version, &best.package.manifest.version) {
            *best = b;
        }
    }
    let mut installed: BTreeMap<String, LocalPlugin> = BTreeMap::new();
    for p in local {
        if p.source == PluginSource::Official || !installed.contains_key(&p.id) {
            installed.insert(p.id.clone(), p);
        }
    }
    (offered.into_values().cloned().collect(), installed.into_values().collect())
}

#[cfg(test)]
mod tests;
