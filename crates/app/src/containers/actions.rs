//! Confirmation keys bind a watch, action and full target identity. Resolve and check the operation
//! under one lock before dispatch. Presentation text and live status never identify a target.

use super::*;
use rokan_core::collect::docker::{self, Action, ComposeAction};
use std::sync::Arc;

impl ContainerAction {
    pub(super) fn label(self) -> &'static str {
        use ContainerAction::*;
        match self {
            Start => "containers-start",
            Stop => "containers-stop",
            Restart => "containers-restart",
            Remove { .. } => "containers-remove",
            StartAll => "containers-start-all",
            StopAll => "containers-stop-all",
            RestartAll => "containers-restart-all",
            Rebuild => "containers-rebuild",
            Down => "containers-down",
            RemoveImage => "containers-remove-image",
            PruneImages => "containers-prune",
            PruneSystem => "containers-prune-system",
            RemoveVolume => "containers-remove-volume",
            RemoveNetwork => "containers-remove-network",
        }
    }
}

impl State {
    pub(super) fn confirmation_key(&self, target: &str, action: ContainerAction, op: &Operation) -> Option<ContainerConfirmationKey> {
        let identity = match op {
            Operation::Container(row, Action::Stop | Action::Remove { .. }) => Identity::Name(row.name.clone()),
            Operation::Compose(project, ComposeAction::Stop | ComposeAction::Down, members) => Identity::Compose {
                files: project.config_files.clone(),
                members: members.clone(),
            },
            Operation::Image(image) => Identity::Image {
                id: image.id.clone(),
                repository: image.repository.clone(),
                tag: image.tag.clone(),
                dangling: image.dangling,
            },
            Operation::Prune => Identity::Prune(self.dangling().map(|image| image.id.clone()).collect()),
            Operation::Volume(_) => Identity::Volume,
            Operation::Network { name, .. } => Identity::Name(name.clone()),
            Operation::PruneSystem if target == self.view.connection => Identity::System,
            _ => return None,
        };
        Some(ContainerConfirmationKey {
            epoch: self.epoch,
            target: target.into(),
            action,
            identity,
        })
    }

    pub(super) fn resolve(&self, target: &str, action: ContainerAction) -> Result<Operation, ContainersError> {
        use ContainerAction::*;
        let view = &self.view;
        let container = |a| self.container(target).cloned().map(|c| Operation::Container(c, a)).ok_or_else(changed);
        let compose = |a| {
            self.project(target)
                .cloned()
                .map(|p| Operation::Compose(p, a, docker::project_members(self.containers().iter(), target)))
        };
        let unused = |reason: &Option<String>, op| match reason {
            Some(message) => Err(ContainersError::Failed { message: message.clone() }),
            None => Ok(op),
        };
        match action {
            Start => container(Action::Start),
            Stop => container(Action::Stop),
            Restart => container(Action::Restart),
            Remove { volumes } => container(Action::Remove { volumes }),
            StartAll => compose(ComposeAction::Start),
            StopAll => compose(ComposeAction::Stop),
            RestartAll => compose(ComposeAction::Restart),
            Down => compose(ComposeAction::Down),
            Rebuild => compose(ComposeAction::Rebuild),
            PruneSystem => Ok(Operation::PruneSystem),
            RemoveImage | PruneImages if view.tab != Tab::Images => Err(changed()),
            RemoveVolume if view.tab != Tab::Volumes => Err(changed()),
            RemoveNetwork if view.tab != Tab::Networks => Err(changed()),
            _ if view.loading_resources => Err(failed("containers-loading")),
            RemoveImage => {
                let mut matches = self.rows.images.iter().filter(|r| r.image.id == target || r.row_id == target);
                let row = matches.next().ok_or_else(changed)?;
                if matches.next().is_some() {
                    return Err(changed());
                }
                unused(&row.disabled_reason, Operation::Image(row.image.clone()))
            }
            PruneImages => {
                if self.rows.images.iter().any(|r| r.image.dangling && r.disabled_reason.is_none()) {
                    Ok(Operation::Prune)
                } else {
                    Err(failed("containers-no-dangling"))
                }
            }
            RemoveVolume => {
                let row = self.rows.volumes.iter().find(|r| r.volume.name == target).ok_or_else(changed)?;
                unused(&row.disabled_reason, Operation::Volume(target.into()))
            }
            RemoveNetwork => {
                let row = self.rows.networks.iter().find(|r| r.network.id == target).ok_or_else(changed)?;
                unused(
                    &row.disabled_reason,
                    Operation::Network {
                        id: target.into(),
                        name: row.network.name.clone(),
                    },
                )
            }
        }
    }
}

impl Inner {
    pub(super) async fn execute(
        self: &Arc<Self>,
        Session { host, epoch, link, ticket }: Session,
        target: String,
        action: &str,
        op: Operation,
    ) -> Result<String, ContainersError> {
        self.core.admit_unlocked().map_err(|_| failed("containers-unavailable"))?;
        let refresh_details = matches!(
            &op,
            Operation::Container(_, Action::Restart | Action::Start)
                | Operation::Compose(_, ComposeAction::Restart | ComposeAction::Start | ComposeAction::Rebuild, _)
        );
        let result = link.apply(op).await.map_err(ContainersError::from);
        let mut state = self.state.lock().unwrap();
        if state.cleared_at <= epoch && self.core.admit_unlocked().is_ok() {
            state.record(host, target, action, result.is_ok());
            if state.epoch != epoch && state.host == Some(host) {
                state.view.revision += 1;
                drop(state);
                self.core.notify_only(ModelId::Containers);
                return result;
            }
        }
        if state.epoch == epoch {
            if state.ticket != ticket {
                state.refresh.notify_one();
                drop(state);
                self.notify();
                return Err(changed());
            }
            if refresh_details
                && result.is_ok()
                && let Some(id) = state.view.selected.clone()
            {
                state.clear_selection();
                self.inspect(&mut state, id);
            }
            state.refresh.notify_one();
            if state.view.sheet.is_none() {
                state.view.error = result.as_ref().err().map(ToString::to_string);
            }
            drop(state);
            self.notify();
        }
        result
    }
}

impl State {
    pub(super) fn confirmed(&self, key: &ContainerConfirmationKey, volumes: bool) -> Result<Operation, ContainersError> {
        let mut op = self.resolve(&key.target, key.action).map_err(|_| changed())?;
        if self.confirmation_key(&key.target, key.action, &op).as_ref() != Some(key) {
            self.refresh.notify_one();
            return Err(changed());
        }
        if volumes && let Operation::Container(_, Action::Remove { volumes }) = &mut op {
            *volumes = true;
        }
        Ok(op)
    }

    fn offer(&mut self, confirmation: Confirmation) {
        self.view.pending = Some(ContainerRequest {
            id: self.ticket,
            target: confirmation.key.target.clone(),
            action: confirmation.key.action,
            confirmation,
        });
    }
}

impl Inner {
    fn dispatch(self: &Arc<Self>, session: Session, target: String, action: ContainerAction, op: Operation) {
        let inner = self.clone();
        self.core.spawn(async move {
            let _ = inner.execute(session, target, action.label(), op).await;
        });
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Containers {
    pub fn request_prune(&self) {
        self.request_action(String::new(), ContainerAction::PruneSystem);
    }

    pub fn request_action(&self, target: String, action: ContainerAction) {
        use ContainerAction::*;
        let mut state = self.inner.state.lock().unwrap();
        if state.view.sheet.is_some() || state.view.pending.is_some() || state.view.estimating || self.inner.core.admit_unlocked().is_err() {
            return;
        }
        if matches!(
            action,
            Start | Stop | Restart | Remove { .. } | StartAll | StopAll | RestartAll | Rebuild | Down
        ) && state.view.tab != Tab::Containers
        {
            return;
        }
        state.ticket += 1;
        let Ok(session) = state.session() else { return };
        let notify = state.view.error.take().is_some();
        if matches!(action, Start | Restart | StartAll | RestartAll | Rebuild) {
            match state.resolve(&target, action) {
                Ok(op) => self.inner.dispatch(session, target, action, op),
                Err(e) => state.view.error = Some(e.to_string()),
            }
            if !notify && state.view.error.is_none() {
                return;
            }
        } else {
            let confirmation = state.confirmation(target, action);
            match action {
                PruneSystem => state.view.estimating = true,
                _ if confirmation.is_none() => {
                    if notify {
                        drop(state);
                        self.inner.notify();
                    }
                    return;
                }
                Remove { volumes: false } | Down => {}
                _ => {
                    state.offer(confirmation.unwrap());
                    drop(state);
                    self.inner.notify();
                    return;
                }
            }
            let inner = self.inner.clone();
            self.inner.core.spawn(async move {
                let result = match confirmation {
                    None => session.system_prune_confirmation().await,
                    Some(c) if action == Down => c.down(session.link.as_ref()).await,
                    Some(c) => c.removal(session.link.as_ref()).await,
                };
                let mut state = inner.state.lock().unwrap();
                if state.ticket != session.ticket || inner.core.admit_unlocked().is_err() {
                    return;
                }
                state.view.estimating = false;
                match result {
                    Ok(c) if state.confirmed(&c.key, false).is_ok() => state.offer(c),
                    Ok(_) => state.view.error = Some(changed().to_string()),
                    Err(e) => state.view.error = Some(e.to_string()),
                }
                drop(state);
                inner.notify();
            });
            if !notify && !state.view.estimating {
                return;
            }
        }
        drop(state);
        self.inner.notify();
    }

    pub fn answer_request(&self, id: u64, accept: bool, volumes: bool) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.pending.as_ref().map(|p| p.id) != Some(id) {
            return;
        }
        let request = state.view.pending.take().unwrap();
        if accept && self.inner.core.admit_unlocked().is_ok() {
            match (state.session(), state.confirmed(&request.confirmation.key, volumes)) {
                (Ok(session), Ok(op)) => self.inner.dispatch(session, request.target, request.action, op),
                _ => state.view.error = Some(changed().to_string()),
            }
        }
        drop(state);
        self.inner.notify();
    }
}
