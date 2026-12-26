//! One ticket per question, consumed before any I/O. Locking discards unanswered tickets.
//! Recheck the lock generation after each operation and bind editor retries to the original
//! opening. Only a manual question permits a manual request. Always probe again after a batch.

use super::{App, AppError, BackendError, failed};
use crate::deployments::{ActionPrompt, DeleteTarget, PromptAnswer, RevokeStep, RevokeTarget};
use crate::editor::EditorDelete;
use crate::i18n::{self, Text};

enum Delete {
    Hosts(Vec<String>),
    Key(String),
    Editor(EditorDelete),
}

enum Question {
    Single,
    Delete,
    Manual,
}

pub(super) struct Flow {
    generation: u64,
    delete: Option<Delete>,
    targets: Vec<RevokeTarget>,
    index: usize,
    question: Question,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    pub fn begin_revoke(&self, connection: String, deployment: String, label: String) -> RevokeStep {
        let Some(generation) = self.core.unlocked() else {
            return RevokeStep::Cancelled;
        };
        let flow = Flow {
            generation,
            delete: None,
            targets: vec![RevokeTarget {
                connection,
                deployment,
                label: String::new(),
                manual_reason: None,
            }],
            index: 0,
            question: Question::Single,
        };
        flow.ask(self, label)
    }

    pub async fn begin_delete(&self, target: DeleteTarget) -> RevokeStep {
        let Some(generation) = self.core.unlocked() else {
            return RevokeStep::Cancelled;
        };
        let delete = match target {
            DeleteTarget::Hosts { ids } => Delete::Hosts(ids),
            DeleteTarget::Key { id } => Delete::Key(id),
            DeleteTarget::Editor => match self.editor.delete_target() {
                Some(target) => Delete::Editor(target),
                None => return outcome(Err(failed(&BackendError::Unavailable))),
            },
        };
        let result = delete.run(self, vec![]).await;
        if self.core.unlocked() != Some(generation) {
            return RevokeStep::Cancelled;
        }
        let Err(AppError::RevokeFirst { message, targets }) = result else {
            return outcome(result);
        };
        Flow {
            generation,
            delete: Some(delete),
            targets,
            index: 0,
            question: Question::Delete,
        }
        .ask(self, message)
    }

    pub async fn answer_revoke(&self, ticket: u64, answer: PromptAnswer) -> RevokeStep {
        let request = self.core.lock.lock().unwrap().revocations.remove(&ticket);
        let Some(mut flow) = request else { return RevokeStep::Cancelled };
        if !flow.current(self) {
            return RevokeStep::Cancelled;
        }
        if answer == PromptAnswer::Cancel || (answer == PromptAnswer::Other && !matches!(flow.question, Question::Delete)) {
            return flow.stop(None);
        }
        if matches!(flow.question, Question::Delete) && (answer == PromptAnswer::Other || flow.local_only()) {
            let keep = flow.targets.iter().map(|t| t.deployment.clone()).collect();
            return flow.finish(self, keep).await;
        }
        let mut manual = matches!(flow.question, Question::Manual);
        while let Some(target) = flow.targets.get(flow.index) {
            let result = self.keys.revoke(target.connection.clone(), target.deployment.clone(), manual).await;
            if !flow.current(self) {
                return RevokeStep::Cancelled;
            }
            match result {
                Err(AppError::AlternativeConfirm { message }) if !manual => {
                    flow.question = Question::Manual;
                    return flow.ask(self, message);
                }
                Err(error) => return flow.stop(Some(error.to_string())),
                Ok(()) => flow.index += 1,
            }
            manual = false;
        }
        flow.finish(self, vec![]).await
    }
}

impl Delete {
    async fn run(&self, app: &App, keep: Vec<String>) -> Result<(), AppError> {
        match self {
            Self::Hosts(ids) => app.hosts.delete(ids.clone(), keep).await,
            Self::Key(id) => app.keys.delete(id.clone(), keep).await,
            Self::Editor(target) => app.editor.delete_captured(*target, keep).await,
        }
    }
}

impl Flow {
    fn current(&self, app: &App) -> bool {
        app.core.unlocked() == Some(self.generation)
            && app.core.admit().is_ok()
            && match self.delete {
                Some(Delete::Editor(target)) => app.editor.delete_target() == Some(target),
                _ => true,
            }
    }

    fn local_only(&self) -> bool {
        self.targets.iter().any(|target| target.manual_reason.is_some())
    }

    fn ask(self, app: &App, mut message: String) -> RevokeStep {
        if !self.current(app) {
            return RevokeStep::Cancelled;
        }
        let lang = i18n::current();
        let text = |id| Text::new(id).render(&lang);
        let (title, action, other, identifier) = match self.question {
            Question::Single => ("ui-deploy-revoke-confirm", "ui-deploy-revoke", None, "deployment-revoke"),
            Question::Manual => ("ui-deploy-revoke-manual", "ui-deploy-revoke", None, "deployment-revoke-manual"),
            Question::Delete => {
                let local = "ui-delete-revoke-local-only";
                let only = self.local_only();
                for target in &self.targets {
                    message.push('\n');
                    message.push_str(&target.label);
                    if let Some(reason) = &target.manual_reason {
                        message.push_str(" · ");
                        message.push_str(reason);
                    }
                }
                message.push('\n');
                message.push_str(&text(if only { "ui-delete-revoke-unavailable" } else { "ui-delete-revoke-keeps" }));
                if only {
                    (local, local, None, "delete-revoke")
                } else {
                    ("ui-delete-revoke-title", "ui-delete-revoke-then-delete", Some(text(local)), "delete-revoke")
                }
            }
        };
        let ticket = {
            let mut slot = app.core.lock.lock().unwrap();
            if slot.locked || slot.generation != self.generation {
                return RevokeStep::Cancelled;
            }
            slot.revoke_ticket += 1;
            let ticket = slot.revoke_ticket;
            slot.revocations.insert(ticket, self);
            ticket
        };
        RevokeStep::Ask {
            prompt: ActionPrompt {
                ticket,
                title: text(title),
                message,
                action: text(action),
                other,
                cancel: text("ui-cancel"),
                identifier: identifier.into(),
                warning: None,
                grants: Vec::new(),
            },
        }
    }

    fn stop(&self, error: Option<String>) -> RevokeStep {
        if error.is_none() && self.index == 0 {
            return RevokeStep::Cancelled;
        }
        let lang = i18n::current();
        let mut message = error.unwrap_or_else(|| Text::new("ui-delete-revoke-cancelled").render(&lang));
        if self.delete.is_some() {
            let (done, remaining) = self.targets.split_at(self.index);
            for (title, rows) in [("ui-delete-revoke-done", done), ("ui-delete-revoke-remaining", remaining)] {
                if rows.is_empty() {
                    continue;
                }
                message.push('\n');
                message.push_str(&Text::new(title).render(&lang));
                for row in rows {
                    message.push_str("\n· ");
                    message.push_str(&row.label);
                }
            }
        }
        RevokeStep::Failed { message }
    }

    async fn finish(&self, app: &App, keep: Vec<String>) -> RevokeStep {
        let Some(delete) = &self.delete else { return RevokeStep::Done };
        let result = delete.run(app, keep).await;
        if app.core.unlocked() != Some(self.generation) {
            return RevokeStep::Cancelled;
        }
        outcome(result)
    }
}

fn outcome(result: Result<(), AppError>) -> RevokeStep {
    match result {
        Ok(()) => RevokeStep::Done,
        Err(error) => RevokeStep::Failed { message: error.to_string() },
    }
}
