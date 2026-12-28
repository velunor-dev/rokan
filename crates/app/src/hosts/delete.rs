//! Host deletion shared by the table and editor. Check the whole batch for
//! revocation requirements before deleting anything. Report jump dependencies before
//! asking for revocation. Once admitted, deletions can partially succeed. Clean up background connections,
//! recent paths and forwards for committed deletions even if other rows failed.

use super::Inner;
use crate::app::{AppError, failed};
use crate::backend::BackendError;
use crate::deployments::{ask_first, revoke_first};
use crate::errors::error_text;
use crate::i18n::{self, Arg, Text};
use rokan_core::connections::ConnectionError;
use std::collections::HashMap;
use uuid::Uuid;

impl Inner {
    pub(super) async fn delete(&self, ids: Vec<String>, keep: Vec<String>) -> Result<(), AppError> {
        let mut failures = Vec::new();
        let mut before = HashMap::new();
        let present: Vec<Uuid> = ids.iter().filter_map(|id| Uuid::parse_str(id).ok()).collect();
        let backend = &*self.core.backend;
        let mut records = Vec::new();
        for &id in &present {
            records.extend(backend.deployments_for_connection(id).await.map_err(|e| failed(&e))?);
        }
        let targets = revoke_first(&self.core, records, &keep).await.map_err(|e| failed(&e))?;
        if !targets.is_empty() {
            let connections = backend.connections().await.map_err(|e| failed(&e))?;
            for &id in &present {
                let by: Vec<Uuid> = connections
                    .iter()
                    .filter(|profile| profile.jump.contains(&id))
                    .map(|profile| profile.id)
                    .collect();
                if !by.is_empty() {
                    failures.push(Failure::InUse { id, by });
                }
            }
            before.extend(connections.into_iter().map(|profile| (profile.id, profile.name)));
            if failures.is_empty() {
                return ask_first(targets);
            }
            return Err(self.report(&failures, &before));
        }
        let mut deleted = Vec::new();
        let mut monitor_changed = false;
        for id in ids {
            let Ok(id) = Uuid::parse_str(&id) else {
                failures.push(Failure::Other(error_text(&BackendError::Connection(ConnectionError::NotFound))));
                continue;
            };
            let _commit = self.core.root_commit().await;
            match self.core.backend.delete_connection(id).await {
                Ok(()) => {
                    monitor_changed |= self.core.remove_host_info(id);
                    monitor_changed |= self.core.bench.remove(id);
                    deleted.push(id);
                }
                Err(BackendError::Connection(ConnectionError::InUse { by })) => {
                    let state = self.lock();
                    for known in by.iter().chain([&id]) {
                        if let Some(name) = state.data.name(*known) {
                            before.entry(*known).or_insert_with(|| name.to_owned());
                        }
                    }
                    failures.push(Failure::InUse { id, by });
                }
                Err(e) => failures.push(Failure::Other(error_text(&e))),
            }
        }
        if let Some(app) = self.core.app.get().and_then(std::sync::Weak::upgrade) {
            app.manage().forget_plugins(&deleted);
            app.plugins().forget(&deleted);
            app.costs().unlist(&deleted).await;
        }
        self.recents.deleted(&deleted);
        let cleanup = if deleted.is_empty() {
            Ok(())
        } else {
            self.background.removed(&deleted).await
        };
        let _ = self.reload().await;
        if monitor_changed {
            self.core.notify(crate::app::ModelId::Monitor);
        }
        if !deleted.is_empty() {
            self.forwards.refresh().await;
        }
        if failures.is_empty() {
            return cleanup;
        }
        let failure = self.report(&failures, &before);
        match cleanup {
            Ok(()) => Err(failure),
            Err(error) => Err(AppError::Failed {
                message: format!("{failure}\n{error}"),
            }),
        }
    }

    fn report(&self, failures: &[Failure], before: &HashMap<Uuid, String>) -> AppError {
        let lang = i18n::current();
        let state = self.lock();
        let name = |id: &Uuid| {
            state
                .data
                .name(*id)
                .or_else(|| before.get(id).map(String::as_str))
                .map_or_else(|| id.to_string(), str::to_owned)
        };
        let lines: Vec<String> = failures
            .iter()
            .map(|failure| match failure {
                Failure::InUse { id, by } => Text::new("hosts-delete-in-use")
                    .arg("name", Arg::Str(name(id)))
                    .arg("by", Arg::Str(i18n::list(&by.iter().map(name).collect::<Vec<_>>(), &lang)))
                    .render(&lang),
                Failure::Other(text) => text.render(&lang),
            })
            .collect();
        AppError::Failed { message: lines.join("\n") }
    }
}

enum Failure {
    InUse { id: Uuid, by: Vec<Uuid> },
    Other(Text),
}
