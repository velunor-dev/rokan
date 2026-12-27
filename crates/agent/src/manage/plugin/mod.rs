//! Unpacked packages live under `root/<id>/<version>-<sha256>/`, with
//! state and plugin data under `data/<id>/`. Every script call re-executes `engine` (the agent binary) as `__js`; the
//! resident agent never starts the script engine itself.
//! One script per plugin at a time: whatever runs a script of a plugin, or changes its registration, holds that
//! plugin (`hold`) and anyone else gets `busy` at once; nothing waits. `stop`, a part of `Server::shutdown` after
//! `stopping` is set, ends the long task (its script is cancelled, a package manager is waited for) and then waits, at
//! most `SETTLE`, for everyone else to let go of their plugin: a script call does so only after its engine's process
//! group has been killed and the engine reaped, a request whose task may no longer start after it has put the
//! registration back.

pub(crate) mod audit;
pub(crate) mod packages;
pub(crate) mod run;
pub(crate) mod source;
pub(crate) mod store;
pub(crate) mod task;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rokan_collect::manage::ManageError;
use rokan_collect::plugins::PluginChunk;

pub(crate) use store::recover;

use super::job::Job;
use crate::serve::lock;

const SETTLE: Duration = Duration::from_secs(5);

pub(crate) struct Plugins {
    pub engine: PathBuf,
    pub root: PathBuf,
    pub data: PathBuf,
    pub job: Job<PluginChunk, task::Subject>,
    busy: Arc<Busy>,
}

#[derive(Default)]
struct Busy {
    ids: Mutex<BTreeSet<String>>,
    released: Condvar,
}

pub(crate) struct Held {
    busy: Arc<Busy>,
    id: String,
}

impl Drop for Held {
    fn drop(&mut self) {
        lock(&self.busy.ids).remove(&self.id);
        self.busy.released.notify_all();
    }
}

impl Plugins {
    pub(crate) fn new(engine: PathBuf, root: PathBuf, data: PathBuf) -> Self {
        Self {
            engine,
            root,
            data,
            job: Job::default(),
            busy: Arc::default(),
        }
    }

    pub(crate) fn hold(&self, id: &str) -> Result<Held, ManageError> {
        if !lock(&self.busy.ids).insert(id.to_owned()) {
            return Err(ManageError::Busy);
        }
        Ok(Held {
            busy: self.busy.clone(),
            id: id.to_owned(),
        })
    }

    pub(crate) fn stop(&self) {
        self.job.finish(true);
        let deadline = Instant::now() + SETTLE;
        let mut ids = lock(&self.busy.ids);
        while !ids.is_empty() {
            let Some(left) = crate::remaining(deadline) else {
                crate::log(format_args!("rokan-agent: plugin scripts still running at stop: {ids:?}"));
                return;
            };
            ids = self.busy.released.wait_timeout(ids, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}
