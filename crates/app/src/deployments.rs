//! Deployment status and action checks shared by the editor and key management. Match the
//! displayed action and bind the request to the current endpoint and user for core to recheck.
//! A revocation blocks deployment actions.
//!
//! Use core's revocability rule. Pre-existing lines are external. The delete gate also covers
//! revocations still marked sent, even after a target change, unless explicitly kept.

use crate::app::{AppError, Core, failed};
use crate::backend::BResult;
use crate::i18n::{self, Arg, Text};
use rokan_core::connections::{ConnectionProfile, Deployment, Found, KeptReason, RevokeStatus, ServerCheck, VerifyStatus, WriteStatus};
use rokan_core::keys::KeyInfo;
use rokan_core::ssh::{DeployRequest, DeployTarget, Revocable};

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DeploymentStatus {
    pub write: String,
    pub verify: String,
    pub detail: Option<String>,
    pub revoke: Option<String>,
    pub revoke_notes: Vec<String>,
    pub action: Option<DeploymentAction>,
    pub revoke_action: Option<RevokeAction>,
    pub outcome: DeploymentOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DeploymentOutcome {
    Pending,
    Warning,
    Failed,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DeploymentAction {
    Resume,
    Verify,
    Redeploy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RevokeAction {
    Revoke,
    Resume,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RevokeTarget {
    pub connection: String,
    pub deployment: String,
    pub label: String,
    pub manual_reason: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ActionPrompt {
    pub ticket: u64,
    pub title: String,
    pub message: String,
    pub action: String,
    pub other: Option<String>,
    pub cancel: String,
    pub identifier: String,
    pub warning: Option<String>,
    pub grants: Vec<crate::ai::SecretGrant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PromptAnswer {
    Action,
    Other,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DeleteTarget {
    Hosts { ids: Vec<String> },
    Key { id: String },
    Editor,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RevokeStep {
    Ask { prompt: ActionPrompt },
    Done,
    Cancelled,
    Failed { message: String },
}

#[cfg(test)]
pub(crate) fn deployment_view(d: &Deployment, current: bool, keys: &[KeyInfo]) -> DeploymentStatus {
    deployment_view_in(d, current, keys, &[], &i18n::current())
}

pub(crate) fn deployment_view_in(d: &Deployment, current: bool, keys: &[KeyInfo], writes: &[uuid::Uuid], lang: &str) -> DeploymentStatus {
    let writing = writes.contains(&d.id);
    let write = match d.write {
        WriteStatus::Pending if writing => "deployment-write-pending",
        WriteStatus::Pending => "deployment-write-unknown",
        WriteStatus::Written => "deployment-write-written",
        WriteStatus::AlreadyPresent => "deployment-write-already-present",
        WriteStatus::AlreadyPresentRestricted => "deployment-write-already-present-restricted",
        WriteStatus::Unsupported => "deployment-write-unsupported",
        WriteStatus::Failed => "deployment-write-failed",
    };
    let verify = match d.verify {
        VerifyStatus::NotRun => "deployment-verify-not-run",
        VerifyStatus::Verified => "deployment-verify-verified",
        VerifyStatus::VerifiedSecondFactor => "deployment-verify-verified-second-factor",
        VerifyStatus::Rejected => "deployment-verify-rejected",
        VerifyStatus::Pending => "deployment-verify-pending",
    };
    let detail = if d.verify == VerifyStatus::Rejected {
        Some("deployment-detail-rejected")
    } else if d.write == WriteStatus::Unsupported {
        Some("deployment-detail-unsupported")
    } else {
        None
    };
    let line = matches!(Revocable::of(d, current), Revocable::Line(_));
    let (revoke, notes) = revocation(d, current, line);
    let render = |id: &'static str| Text::new(id).render(lang);
    DeploymentStatus {
        write: render(write),
        verify: render(verify),
        detail: detail.map(render),
        revoke: revoke.map(render),
        revoke_notes: notes.into_iter().map(render).collect(),
        action: action(d, current && keys.iter().any(|key| key.id == d.key)),
        revoke_action: match d.revoke {
            _ if !line => None,
            Some(RevokeStatus::Sent) => Some(RevokeAction::Resume),
            _ => Some(RevokeAction::Revoke),
        },
        outcome: outcome(d, writing),
    }
}

fn revocation(d: &Deployment, current: bool, line: bool) -> (Option<&'static str>, Vec<&'static str>) {
    let external = matches!(d.write, WriteStatus::AlreadyPresent | WriteStatus::AlreadyPresentRestricted);
    let manual = "deployment-revoke-manual";
    match d.revoke {
        None if external => (Some("deployment-source-external"), vec![]),
        None if d.write == WriteStatus::Written && current && !line => (Some(manual), vec!["deployment-revoke-no-record"]),
        None => (None, vec![]),
        Some(RevokeStatus::Sent) if line => (Some("deployment-revoke-sent"), vec![]),
        Some(RevokeStatus::Sent) => (Some(manual), vec!["deployment-revoke-target-changed"]),
        Some(RevokeStatus::Kept(KeptReason::Failed)) if line => (Some("deployment-revoke-kept"), vec![kept_note(KeptReason::Failed)]),
        Some(RevokeStatus::Kept(reason)) => (Some(manual), vec![kept_note(reason)]),
        Some(RevokeStatus::Revoked { found, manual, server }) => {
            let found = match found {
                Found::Line => None,
                Found::NoLine => Some("deployment-revoke-no-line"),
                Found::NoFile => Some("deployment-revoke-no-file"),
            };
            let server = match server {
                ServerCheck::Refused => None,
                ServerCheck::StillAccepted => Some("deployment-revoke-still-accepted"),
                ServerCheck::Unchecked => Some("deployment-revoke-unchecked"),
            };
            let notes = [found, manual.then_some("deployment-revoke-by-confirmation"), server];
            (Some("deployment-revoke-revoked"), notes.into_iter().flatten().collect())
        }
    }
}

fn kept_note(reason: KeptReason) -> &'static str {
    match reason {
        KeptReason::Ambiguous => "deployment-revoke-ambiguous",
        KeptReason::Changed => "deployment-revoke-changed",
        KeptReason::Denied => "deployment-revoke-denied",
        KeptReason::Failed => "deployment-revoke-failed",
    }
}

fn outcome(d: &Deployment, writing: bool) -> DeploymentOutcome {
    match (d.revoke, d.write, d.verify) {
        (Some(RevokeStatus::Sent), ..) => DeploymentOutcome::Pending,
        (Some(RevokeStatus::Kept(KeptReason::Failed)), ..) => DeploymentOutcome::Failed,
        (
            Some(
                RevokeStatus::Kept(_)
                | RevokeStatus::Revoked {
                    server: ServerCheck::StillAccepted,
                    ..
                },
            ),
            ..,
        ) => DeploymentOutcome::Warning,
        (Some(RevokeStatus::Revoked { .. }), ..) => DeploymentOutcome::Done,
        (None, WriteStatus::Unsupported | WriteStatus::Failed, _) | (None, _, VerifyStatus::Rejected) => DeploymentOutcome::Failed,
        (None, WriteStatus::Pending, _) => {
            if writing {
                DeploymentOutcome::Pending
            } else {
                DeploymentOutcome::Warning
            }
        }
        (None, _, VerifyStatus::NotRun | VerifyStatus::Pending) => DeploymentOutcome::Pending,
        (None, _, VerifyStatus::VerifiedSecondFactor) | (None, WriteStatus::AlreadyPresentRestricted, _) => DeploymentOutcome::Warning,
        (None, ..) => DeploymentOutcome::Done,
    }
}

pub(crate) fn action(d: &Deployment, current_target: bool) -> Option<DeploymentAction> {
    let written = matches!(
        d.write,
        WriteStatus::Written | WriteStatus::AlreadyPresent | WriteStatus::AlreadyPresentRestricted
    );
    match (d.write, d.verify) {
        _ if !current_target || d.revoke.is_some() => None,
        (WriteStatus::Failed, _) | (_, VerifyStatus::Rejected) => Some(DeploymentAction::Redeploy),
        (WriteStatus::Pending, _) => Some(DeploymentAction::Resume),
        (_, VerifyStatus::Pending) if written => Some(DeploymentAction::Verify),
        _ => None,
    }
}

pub(crate) fn request(d: &Deployment, current_target: bool, shown: DeploymentAction) -> Option<DeployRequest> {
    let expected = DeployTarget {
        endpoint: d.target.clone(),
        user: d.user.clone(),
    };
    Some(match action(d, current_target).filter(|current| *current == shown)? {
        DeploymentAction::Resume => DeployRequest::Resume { id: d.id, expected },
        DeploymentAction::Verify => DeployRequest::Verify { id: d.id, expected },
        DeploymentAction::Redeploy => DeployRequest::New { expected },
    })
}

pub(crate) fn current(d: &Deployment, profile: &ConnectionProfile) -> bool {
    (d.target.host.as_str(), d.target.port, d.user.as_str()) == (profile.host.as_str(), profile.port, profile.user.as_str())
}

pub(crate) async fn revoke_first(core: &Core, records: Vec<Deployment>, keep: &[String]) -> BResult<Vec<RevokeTarget>> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let connections = core.backend.connections().await?;
    let keys = core.backend.keys().await?;
    let lang = i18n::current();
    Ok(records
        .iter()
        .filter(|d| !keep.contains(&d.id.to_string()))
        .filter_map(|d| {
            let profile = connections.iter().find(|profile| profile.id == d.connection);
            let current = profile.is_some_and(|profile| current(d, profile));
            let manual_reason = match Revocable::of(d, current) {
                Revocable::Line(_) => None,
                _ if d.revoke == Some(RevokeStatus::Sent) => Some(
                    Text::new(if current {
                        "deployment-revoke-no-record"
                    } else {
                        "deployment-revoke-target-changed"
                    })
                    .render(&lang),
                ),
                _ => return None,
            };
            let name = profile.map(|profile| profile.name.as_str());
            let key = keys.iter().find(|key| key.id == d.key).map(|key| key.name.as_str());
            Some(RevokeTarget {
                manual_reason,
                connection: d.connection.to_string(),
                deployment: d.id.to_string(),
                label: format!(
                    "{} · {} · {}@{}",
                    name.unwrap_or(&d.connection.to_string()),
                    key.unwrap_or(&d.fingerprint),
                    d.user,
                    d.target.authority()
                ),
            })
        })
        .collect())
}

pub(crate) fn ask_first(targets: Vec<RevokeTarget>) -> Result<(), AppError> {
    if targets.is_empty() {
        return Ok(());
    }
    let message = Text::new("error-key-revoke-first")
        .arg("count", Arg::Num(targets.len() as i64))
        .render(&i18n::current());
    Err(AppError::RevokeFirst { message, targets })
}

pub(crate) async fn gate(core: &Core, records: Vec<Deployment>, keep: &[String]) -> Result<(), AppError> {
    ask_first(revoke_first(core, records, keep).await.map_err(|e| failed(&e))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rokan_core::ssh::Endpoint;
    use uuid::Uuid;

    fn record(write: WriteStatus, verify: VerifyStatus) -> Deployment {
        Deployment {
            id: Uuid::from_u128(1),
            connection: Uuid::from_u128(2),
            key: Uuid::from_u128(3),
            fingerprint: "SHA256:k".into(),
            target: Endpoint {
                host: "a.example".into(),
                port: 22,
            },
            user: "root".into(),
            revision: 1,
            write,
            verify,
            updated_at: 0,
            line: None,
            revoke: None,
        }
    }

    #[test]
    fn deployment_outcomes() {
        use DeploymentOutcome::*;
        let cases = [
            (WriteStatus::Failed, VerifyStatus::NotRun, Failed),
            (WriteStatus::Unsupported, VerifyStatus::NotRun, Failed),
            (WriteStatus::Written, VerifyStatus::Rejected, Failed),
            (WriteStatus::Pending, VerifyStatus::NotRun, Warning),
            (WriteStatus::Written, VerifyStatus::Pending, Pending),
            (WriteStatus::Written, VerifyStatus::NotRun, Pending),
            (WriteStatus::Written, VerifyStatus::VerifiedSecondFactor, Warning),
            (WriteStatus::AlreadyPresentRestricted, VerifyStatus::Verified, Warning),
            (WriteStatus::AlreadyPresent, VerifyStatus::Verified, Done),
            (WriteStatus::Written, VerifyStatus::Verified, Done),
        ];
        for (write, verify, outcome) in cases {
            assert_eq!(deployment_view(&record(write, verify), true, &[]).outcome, outcome, "{write:?} {verify:?}");
        }
    }
}
