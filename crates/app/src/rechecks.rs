//! Recheck pending deployments non-interactively once per announced transport line.
//! Match the key id and fingerprint, then reread the connection revision before
//! each check because an earlier success can promote the key and change that revision.
//! Pass the expected record to core. Lock and shutdown cancel the queue.
//!
//! shortcut: only terminals announce a `Line`, so a connection used only for files or forwards is
//! never rechecked, and each recheck dials a probe of its own; hook those opens in when that matters.

use crate::app::Core;
use crate::deployments::{DeploymentAction, action};
use crate::editor::Editor;
use crate::hosts::Hosts;
use crate::keys::Keys;
use rokan_core::connections::Deployment;
use rokan_core::ssh::Line;
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::task::AbortHandle;
use uuid::Uuid;

pub(crate) struct Rechecks {
    core: Arc<Core>,
    keys: Arc<Keys>,
    editor: Arc<Editor>,
    hosts: Arc<Hosts>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    seen: HashSet<Line>,
    queue: VecDeque<Uuid>,
    running: Option<(u64, AbortHandle)>,
    runs: u64,
}

impl Rechecks {
    pub(crate) fn new(core: Arc<Core>, keys: Arc<Keys>, editor: Arc<Editor>, hosts: Arc<Hosts>) -> Rechecks {
        Rechecks {
            core,
            keys,
            editor,
            hosts,
            state: Mutex::default(),
        }
    }

    pub(crate) fn bound(self: &Arc<Self>, connection: Uuid, line: Line) {
        if self.core.admit().is_err() || self.core.unlocked().is_none() {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if !state.seen.insert(line) {
            return;
        }
        state.queue.push_back(connection);
        if state.running.is_none() {
            state.runs += 1;
            let run = state.runs;
            state.running = Some((run, self.core.spawn(self.clone().run(run)).abort_handle()));
        }
    }

    pub(crate) fn cancel(&self) {
        let mut state = self.state.lock().unwrap();
        state.queue.clear();
        if let Some((_, task)) = state.running.take() {
            task.abort();
        }
    }

    async fn run(self: Arc<Self>, run: u64) {
        loop {
            let connection = {
                let mut state = self.state.lock().unwrap();
                if state.running.as_ref().is_none_or(|(current, _)| *current != run) {
                    return;
                }
                let Some(connection) = state.queue.pop_front() else {
                    state.running = None;
                    return;
                };
                connection
            };
            if self.round(connection).await {
                self.keys.refresh().await;
                self.editor.refresh_connection(connection).await;
                self.hosts.refresh().await;
            }
        }
    }

    async fn round(&self, connection: Uuid) -> bool {
        let backend = &*self.core.backend;
        let Ok(records) = backend.deployments_for_connection(connection).await else {
            return false;
        };
        let pending: Vec<_> = records.into_iter().filter(|d| action(d, true) == Some(DeploymentAction::Verify)).collect();
        if pending.is_empty() {
            return false;
        }
        let Ok(keys) = backend.keys().await else { return false };
        let mut ran = false;
        let current = |d: &Deployment| keys.iter().any(|key| key.id == d.key && key.fingerprint == d.fingerprint);
        for d in pending.into_iter().filter(current) {
            match backend.connection(connection).await {
                Ok(Some(profile)) if profile.revision == d.revision => {}
                Ok(Some(_)) => continue,
                _ => break,
            }
            ran = true;
            let _ = backend.recheck(connection, d.id, d).await;
        }
        ran
    }
}

#[cfg(test)]
mod tests {
    use crate::app::App;
    use crate::backend::Backend;
    use crate::backend::mock::{MockBackend, MockRecheck, MockScenario, method};
    use crate::testing::{make, settle};
    use rokan_core::connections::{AuthRef, ConnectionProfile, Deployment, VerifyStatus, WriteStatus};
    use rokan_core::keys::KeyInfo;
    use rokan_core::ssh::{Line, SessionEvent};
    use uuid::Uuid;

    fn record(profile: &ConnectionProfile, key: &KeyInfo, n: u128, revision: u64) -> Deployment {
        Deployment {
            revision,
            ..crate::testing::record(profile, key, n, WriteStatus::Written, VerifyStatus::Pending)
        }
    }

    fn rechecks(mock: &MockBackend) -> usize {
        mock.calls().iter().filter(|call| *call == method::RECHECK).count()
    }

    async fn verify(mock: &MockBackend, n: u128) -> VerifyStatus {
        let id = Uuid::from_u128(1000 + n);
        let records = mock.deployments_for_key(mock.keys().await.unwrap()[0].id).await.unwrap();
        records.into_iter().find(|d| d.id == id).unwrap().verify
    }

    async fn bound(app: &App, mock: &MockBackend, line: u64) {
        mock.emit_session(0, SessionEvent::Bound(Line(line)));
        settle(app).await;
    }

    #[tokio::test]
    async fn recheck_runs_once_per_line() {
        let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let key = mock.generate_key("k".into()).await.unwrap();
        let web = mock.connections().await.unwrap().remove(0);
        mock.add_deployment(record(&web, &key, 1, web.revision));
        mock.add_deployment(record(&web, &key, 2, web.revision + 1));
        mock.set_recheck(MockRecheck::Keep);
        let keys = app.keys();
        keys.reload().await.unwrap();
        keys.select(key.id.to_string());

        let gate = mock.gate(method::RECHECK, 1);
        app.sessions().connect(web.id.to_string());
        gate.entered().await;
        let line = mock.line(web.id);
        mock.emit_session(0, SessionEvent::Bound(line));
        mock.emit_session(0, SessionEvent::Bound(line));
        mock.emit_session(0, SessionEvent::Bound(Line(99)));
        gate.release();
        settle(&app).await;
        assert_eq!(rechecks(&mock), 2);
        assert_eq!((verify(&mock, 1).await, verify(&mock, 2).await), (VerifyStatus::Pending, VerifyStatus::Pending));

        mock.set_recheck(MockRecheck::Reject);
        bound(&app, &mock, 100).await;
        assert_eq!(rechecks(&mock), 3);
        assert_eq!(verify(&mock, 1).await, VerifyStatus::Rejected);
        assert_eq!(keys.state().selected.unwrap().deployments[0].status.verify, "Verification failed");

        let web = mock.connection(web.id).await.unwrap().unwrap();
        mock.add_deployment(record(&web, &key, 3, web.revision));
        mock.add_deployment(record(&web, &key, 4, web.revision));
        mock.set_recheck(MockRecheck::Pass);
        bound(&app, &mock, 101).await;
        assert_eq!(rechecks(&mock), 4);
        assert_eq!(
            (verify(&mock, 3).await, verify(&mock, 4).await),
            (VerifyStatus::Verified, VerifyStatus::Pending)
        );
        let promoted = mock.connection(web.id).await.unwrap().unwrap();
        assert_eq!((promoted.auth[0].clone(), promoted.revision), (AuthRef::Key(key.id), web.revision + 1));
        assert!(app.prompts().state().pending.is_empty());

        app.set_password(None, "a".into()).await.unwrap();
        let web = promoted;
        mock.add_deployment(record(&web, &key, 5, web.revision));
        mock.add_deployment(record(&web, &key, 6, web.revision));
        app.lock().await;
        bound(&app, &mock, 200).await;
        assert_eq!(rechecks(&mock), 4);
        app.unlock("a".into()).await;

        mock.set_recheck(MockRecheck::Keep);
        let gate = mock.gate(method::RECHECK, 5);
        mock.emit_session(0, SessionEvent::Bound(Line(300)));
        gate.entered().await;
        app.lock().await;
        settle(&app).await;
        assert_eq!((rechecks(&mock), mock.dropped(method::RECHECK)), (5, 1));
        gate.release();
        app.unlock("a".into()).await;
        bound(&app, &mock, 300).await;
        assert_eq!(rechecks(&mock), 5);
        assert!(app.prompts().state().pending.is_empty());
    }

    #[tokio::test]
    async fn recheck_skips_other_fingerprints() {
        let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let key = mock.generate_key("k".into()).await.unwrap();
        let web = mock.connections().await.unwrap().remove(0);
        mock.add_deployment(Deployment {
            fingerprint: "SHA256:other".into(),
            ..record(&web, &key, 2, web.revision)
        });
        mock.set_recheck(MockRecheck::Pass);
        app.sessions().connect(web.id.to_string());
        settle(&app).await;
        let line = mock.line(web.id);
        bound(&app, &mock, line.0).await;
        assert_eq!(rechecks(&mock), 0);
        mock.add_deployment(record(&web, &key, 3, web.revision));
        bound(&app, &mock, 2).await;
        assert_eq!(rechecks(&mock), 1);
    }
}
