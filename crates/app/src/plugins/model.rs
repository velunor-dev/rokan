//! The plugins page: one list of what this app offers, what is on the connected hosts and what is on this computer. The
//! same model installs and updates, wherever it is asked for: from its page, from the page of one host or from a file.
//! Everything about a plugin that is on a host, its page, its removal and going on after a failure, is `ManageModel`'s.
//!
//! An id is one row. The offered package stands for it, or else the installed one with the highest version. A plugin with
//! themes or commands is on this computer and never has hosts.
//! Nothing is read before `open`, `run` or `open_file`. From then on `sync` follows the connected hosts (`hosts.rs`): it
//! runs when the core wakes it, and once a second while a host is still being asked whether it has an agent.
//! `close` ends a dialog, never the work it started: that belongs to its host. A lock or the end of the app stops
//! following. What the hosts were already told to do goes on there, and a host that was not yet is left as it is.
//! `task_on` is why the agent of a host must not be replaced now.
//!
//! Lock order: the state, then the monitor, `manage`, the library, the settings and the lock slot. None of them is changed
//! while the state is held.

mod dialog;
mod hosts;
#[cfg(all(test, feature = "mock"))]
mod tests;
mod view;

pub use dialog::*;
pub use view::*;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use rokan_core::collect::plugins::PluginSource;
use tokio::sync::watch;
use uuid::Uuid;

use super::confirm::Purpose;
use super::library::Library;
use super::list::PluginCommand;
use super::official::Bundle;
use crate::activity::Event;
use crate::app::{Core, ModelId};
use crate::hosts::Hosts;
use crate::i18n::{Arg, Text, current};
use crate::manage::{ManageModel, OutputBlock};
use crate::monitor::Monitor;
use crate::talk::{PAUSE, Talk};
use dialog::Dialog;
use hosts::{Job, Listed, Place};

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Plugins {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    monitor: Arc<Monitor>,
    manage: Arc<ManageModel>,
    library: Arc<Library>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    watching: bool,
    filter: PluginFilter,
    query: String,
    selected: Option<String>,
    dialog: Option<Dialog>,
    places: Vec<Place>,
    listed: BTreeMap<Uuid, Listed>,
    jobs: BTreeMap<(Uuid, String), Job>,
    changing: BTreeMap<String, PluginCommand>,
    from: Option<Uuid>,
    coming: Option<Uuid>,
    serial: u64,
    stop: watch::Sender<bool>,
}

impl State {
    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
}

impl Plugins {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, monitor: Arc<Monitor>, manage: Arc<ManageModel>, library: Arc<Library>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                hosts,
                monitor,
                manage,
                library,
                state: Mutex::default(),
            }),
        }
    }

    pub(crate) fn start(&self) {
        self.inner.core.runtime.spawn(watch_hosts(Arc::downgrade(&self.inner)));
    }

    pub(crate) fn stop(&self) {
        let old = {
            let mut state = self.inner.lock();
            let serial = state.serial;
            std::mem::replace(&mut *state, State { serial, ..State::default() })
        };
        old.stop.send_replace(true);
        for ((host, _), job) in &old.jobs {
            if let Some((action, target)) = job.sent() {
                self.inner.record(*host, Event::ManagementInterrupted { action, target });
            }
        }
        self.inner.core.notify(ModelId::Plugins);
    }

    pub(crate) fn forget(&self, hosts: &[Uuid]) {
        let mut state = self.inner.lock();
        state.jobs.retain(|(host, _), _| !hosts.contains(host));
        state.listed.retain(|host, _| !hosts.contains(host));
        drop(state);
        self.inner.core.notify(ModelId::Plugins);
    }

    pub(crate) fn come_from(&self, host: Uuid) {
        self.inner.edit(|_, state| state.coming = Some(host));
    }

    #[cfg(feature = "mock")]
    pub(crate) fn sample_install(&self, id: &str, hosts: &[Uuid]) {
        self.inner.edit(|inner, state| {
            state.watching = true;
            inner.sync(state);
            if let Some(b) = inner.library.offered().iter().find(|b| b.package.manifest.id == id) {
                hosts.iter().for_each(|host| inner.put(state, b, *host, None, vec![], hosts.len()));
            }
        });
    }

    pub(crate) fn task_on(&self, host: Uuid) -> Option<Text> {
        let state = self.inner.lock();
        let (_, id) = state.jobs.iter().find(|((at, _), job)| *at == host && job.active())?.0;
        Some(Text::new("plugin-task-busy").arg("name", Arg::Str(self.inner.name(&state, id, &current()))))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Plugins {
    pub fn view(&self) -> PluginsView {
        self.inner.core.snapshot(|| self.inner.view(), |view| *view = PluginsView::default())
    }

    pub fn dialog(&self) -> Option<PluginsDialog> {
        self.inner.core.snapshot(|| self.inner.dialog(), |dialog| *dialog = None)
    }

    pub fn open(&self) {
        self.inner.edit(|inner, state| {
            state.from = state.coming.take();
            inner.renew(state);
        });
        self.inner.look(false);
    }

    /// «Check for updates»: reads the catalog and the hosts again.
    pub fn check(&self) {
        self.inner.edit(Inner::renew);
        self.inner.look(true);
    }

    pub fn set_filter(&self, filter: PluginFilter) {
        self.inner.edit(|_, state| state.filter = filter);
    }

    pub fn set_query(&self, query: String) {
        self.inner.edit(|_, state| state.query = query);
    }

    pub fn select(&self, id: Option<String>) {
        self.inner.edit(|_, state| state.selected = id);
    }

    /// Install, update and reinstall go to hosts, or to this computer for a local plugin. With `host`, only that one is
    /// chosen at first. Uninstall takes a local plugin away, Retry repeats what did not reach `host`, Files shows the
    /// offered package. The other commands are those of `ManageModel::run_plugin_command`.
    pub fn run(&self, id: String, command: PluginCommand, host: Option<String>) {
        let host = host.and_then(|host| Uuid::parse_str(&host).ok());
        self.inner.edit(|inner, state| {
            state.watching = true;
            inner.sync(state);
            let offered = || inner.library.offered().into_iter().find(|b| b.package.manifest.id == id);
            let purpose = match command {
                PluginCommand::Install => Purpose::Install,
                PluginCommand::Update => Purpose::Update,
                PluginCommand::Reinstall => Purpose::Reinstall,
                PluginCommand::Retry => return host.map_or((), |host| inner.again(state, host, id)),
                PluginCommand::Uninstall => return inner.ask_removal(state, &id),
                PluginCommand::Files => return offered().map_or((), |b| inner.show_files(state, b)),
                PluginCommand::ForceRemove | PluginCommand::Cancel | PluginCommand::Refresh => return,
            };
            match offered() {
                Some(b) if b.package.manifest.is_local() => inner.install_here(state, b),
                Some(b) => inner.ask_hosts(state, b, purpose, host),
                None => {}
            }
        });
    }

    pub fn open_file(&self, path: String) {
        let inner = self.inner.clone();
        self.inner.core.spawn(async move {
            let file = std::path::Path::new(&path).file_name().map(|name| name.to_string_lossy().into_owned());
            let read = tokio::task::spawn_blocking(move || dialog::read_file(&path)).await;
            inner.edit(|inner, state| {
                state.watching = true;
                inner.sync(state);
                inner.offer_file(state, read.ok(), file.unwrap_or_default());
            });
        });
    }

    pub fn set_target(&self, ticket: u64, host: String, on: bool) {
        self.inner.edit(|inner, state| inner.set_target(state, ticket, &host, on));
    }

    pub fn set_version(&self, ticket: u64, index: u32) {
        self.inner.edit(|inner, state| inner.set_version(state, ticket, index as usize));
    }

    /// `ports`: the `index` of each port to open. They count for every chosen host.
    pub fn answer(&self, ticket: u64, accept: bool, ports: Vec<u32>) {
        if accept {
            self.inner.edit(|inner, state| inner.accept(state, ticket, ports));
        } else {
            self.close(ticket);
        }
    }

    pub fn close(&self, ticket: u64) {
        self.inner.edit(|_, state| {
            state.dialog.take_if(|dialog| dialog.ticket == ticket);
        });
    }

    pub fn file(&self, ticket: u64, index: u32, offset: u64, limit: u32) -> OutputBlock {
        let read = || {
            let state = self.inner.lock();
            let dialog = state.dialog.as_ref().filter(|dialog| dialog.ticket == ticket)?;
            Some((dialog.bundle()?.clone(), dialog.reader.clone()))
        };
        let found = self.inner.core.snapshot(read, |found| *found = None);
        found.map_or_else(OutputBlock::default, |(b, reader)| reader.lock().unwrap().block(&b, index, offset, limit))
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn edit(self: &Arc<Self>, change: impl FnOnce(&Arc<Self>, &mut State)) {
        if self.core.admit_unlocked().is_err() {
            return;
        }
        change(self, &mut self.lock());
        self.core.notify(ModelId::Plugins);
    }

    fn look(self: &Arc<Self>, force: bool) {
        let library = self.library.clone();
        self.core.spawn(async move { library.check(force).await });
    }

    fn talk(&self, state: &State) -> Talk {
        Talk {
            core: self.core.clone(),
            monitor: self.monitor.clone(),
            generation: self.core.unlocked(),
            stop: Some(state.stop.subscribe()),
        }
    }

    fn record(&self, host: Uuid, event: Event) {
        if self.core.record(event, Some((host, self.hosts.name(host))), None, None) {
            self.core.notify(ModelId::Activity);
        }
    }

    fn install_here(self: &Arc<Self>, state: &mut State, b: Arc<Bundle>) {
        let id = b.package.manifest.id.clone();
        let name = super::text::name(&b.package.manifest, &current());
        let library = self.library.clone();
        self.change_here(state, id, (PluginCommand::Install, name), async move { library.install(b).await });
    }

    fn remove_here(self: &Arc<Self>, state: &mut State, id: String) {
        let name = self.name(state, &id, &current());
        let (library, gone) = (self.library.clone(), id.clone());
        self.change_here(state, id, (PluginCommand::Uninstall, name), async move { library.remove(&gone).await });
    }

    fn change_here(
        self: &Arc<Self>,
        state: &mut State,
        id: String,
        (command, name): (PluginCommand, String),
        work: impl Future<Output = Result<(), crate::app::AppError>> + Send + 'static,
    ) {
        if state.changing.contains_key(&id) {
            return;
        }
        state.changing.insert(id.clone(), command);
        let inner = self.clone();
        self.core.spawn(async move {
            let result = work.await;
            inner.edit(|_, state| {
                state.changing.remove(&id);
                if let Err(error) = result {
                    let task = if command == PluginCommand::Uninstall { "uninstall" } else { "install" };
                    let title = super::say("plugin-dialog-failed", &[("task", task), ("name", &name)], &current());
                    state.refuse(title, error.to_string(), None);
                }
            });
        });
    }

    fn installed_here(&self, id: &str) -> Option<PluginSource> {
        self.library.installed().iter().find(|p| p.id == id).map(|p| p.source)
    }
}

async fn watch_hosts(model: Weak<Inner>) {
    let Some(wake) = model.upgrade().map(|inner| inner.core.plugin_wake.clone()) else {
        return;
    };
    loop {
        let Some(inner) = model.upgrade().filter(|inner| !inner.core.closed.load(Ordering::SeqCst)) else {
            return;
        };
        let waiting = {
            let mut state = inner.lock();
            let changed = inner.sync(&mut state);
            let waiting = state.places.iter().any(Place::pending);
            drop(state);
            if changed {
                inner.core.notify(ModelId::Plugins);
            }
            waiting
        };
        drop(inner);
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(PAUSE), if waiting => {}
        }
    }
}
