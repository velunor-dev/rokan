//! No environment values are part of snapshots, diagnostics or activity. Only a deliberate reveal
//! returns them.

use super::{Container, ContainerDetails, ContainersError, Inner, Project, State, changed, current, failed, stop};
use rokan_core::ssh::DockerError;
use std::sync::Arc;

impl State {
    pub(super) fn clear_selection(&mut self) {
        stop(&mut self.inspect);
        self.env.clear();
        self.details = None;
        self.view.disclosure_version += 1;
        self.view.details = None;
        self.view.selected = None;
    }
    pub(super) fn containers(&self) -> &[Container] {
        let watched = self.host.filter(|_| self.selectable()).and_then(|host| self.index.get(&host));
        watched.map_or(&[], Vec::as_slice)
    }
    pub(super) fn container(&self, id: &str) -> Option<&Container> {
        self.containers().iter().find(|c| c.id == id)
    }
    pub(super) fn show_details(&mut self) {
        self.view.details = self.details.as_ref().map(|raw| {
            let listed = self.container(&raw.id).map_or("", |row| &row.ports);
            ContainerDetails::new(raw, &self.env, listed, self.lang)
        });
    }
    pub(super) fn project(&self, target: &str) -> Result<&Project, ContainersError> {
        if self.view.compose.is_none() {
            return Err(failed("containers-no-compose"));
        }
        self.view
            .projects
            .iter()
            .find(|p| p.name == target && !p.config_files.is_empty())
            .ok_or_else(changed)
    }
}

impl Inner {
    pub(super) fn inspect(self: &Arc<Self>, state: &mut State, id: String) {
        if let Ok(super::Session { link, .. }) = state.session()
            && state.container(&id).is_some()
        {
            state.view.selected = Some(id.clone());
            let inner = self.clone();
            state.inspect = Some(
                self.core
                    .spawn(async move {
                        let result = link.details(&id).await;
                        let mut state = inner.state.lock().unwrap();
                        if !current(&state.inspect) {
                            return;
                        }
                        state.inspect = None;
                        match result {
                            Ok(mut d) if state.container(&id).is_some_and(|row| row.name == d.name) => {
                                state.env = std::mem::take(&mut d.env)
                                    .iter()
                                    .filter_map(|s| s.split_once('='))
                                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                                    .collect();
                                state.details = Some(d);
                                state.show_details();
                            }
                            Err(DockerError::Changed) | Ok(_) => {
                                state.say(DockerError::Changed.into());
                                state.refresh.notify_one();
                            }
                            Err(e) => state.say(e.into()),
                        }
                        drop(state);
                        inner.notify();
                    })
                    .abort_handle(),
            );
        }
    }
}
