//! Mock revocation tests covering deployment records and deletion safeguards shared by
//! the host list, editor and key manager.

use crate::app::{App, AppError};
use crate::backend::Backend;
use crate::backend::mock::{MockAlternative, MockBackend, MockScenario, method};
use crate::deployments::{ActionPrompt, DeleteTarget, DeploymentStatus, PromptAnswer, RevokeAction, RevokeStep, RevokeTarget};
use crate::i18n::Text;
use crate::testing::{add, make, settle};
use rokan_core::connections::{
    AuthRef, ConnectionDraft, ConnectionProfile, Deployment, Found, KeptReason, RevokeStatus, SecretChange, ServerCheck, VerifyStatus, WriteStatus,
};
use rokan_core::keys::KeyInfo;
use rokan_core::ssh::{Endpoint, Line, SessionEvent};
use std::sync::Arc;
use uuid::Uuid;

fn draft(name: &str, host: &str, auth: Vec<AuthRef>) -> ConnectionDraft {
    crate::testing::draft(name, host, auth, Vec::new())
}

fn record(profile: &ConnectionProfile, key: &KeyInfo, n: u128) -> Deployment {
    crate::testing::record(profile, key, n, WriteStatus::Written, VerifyStatus::Verified)
}

fn id(n: u128) -> String {
    Uuid::from_u128(1000 + n).to_string()
}

fn en(id: &'static str) -> String {
    Text::new(id).render("en")
}

fn revokes(mock: &MockBackend) -> Vec<String> {
    mock.calls().into_iter().filter(|call| call.starts_with(method::REVOKE)).collect()
}

async fn stored(mock: &MockBackend, connection: Uuid, n: u128) -> Option<Deployment> {
    let records = mock.deployments_for_connection(connection).await.unwrap();
    records.into_iter().find(|d| d.id == Uuid::from_u128(1000 + n))
}

async fn setup() -> (Arc<App>, Arc<MockBackend>, KeyInfo, ConnectionProfile) {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let key = mock.generate_key("k".into()).await.unwrap();
    let web = add(&mock, "web", vec![AuthRef::Password]).await;
    (app, mock, key, web)
}

fn keys_rows(app: &App, key: &KeyInfo) -> Vec<(String, DeploymentStatus)> {
    let keys = app.keys();
    keys.select(key.id.to_string());
    keys.state().selected.unwrap().deployments.into_iter().map(|d| (d.id, d.status)).collect()
}

type Edit = fn(&mut Deployment);

#[tokio::test]
async fn revoke_action_only_on_revocable_rows() {
    let (app, mock, key, web) = setup().await;
    let rows: Vec<(u128, Edit)> = vec![
        (1, |_| {}),
        (2, |d| d.write = WriteStatus::AlreadyPresent),
        (3, |d| d.write = WriteStatus::AlreadyPresentRestricted),
        (4, |d| d.target.host = "old.example".into()),
        (5, |d| {
            d.revoke = Some(RevokeStatus::Revoked {
                found: Found::NoLine,
                manual: true,
                server: ServerCheck::StillAccepted,
            })
        }),
        (6, |d| d.revoke = Some(RevokeStatus::Kept(KeptReason::Ambiguous))),
        (7, |d| {
            d.revoke = Some(RevokeStatus::Sent);
            d.verify = VerifyStatus::Pending;
        }),
        (8, |d| {
            d.revoke = Some(RevokeStatus::Sent);
            d.target.host = "old.example".into();
        }),
        (9, |d| d.line = None),
        (10, |d| d.revoke = Some(RevokeStatus::Kept(KeptReason::Failed))),
    ];
    for (n, edit) in &rows {
        let mut d = record(&web, &key, *n);
        edit(&mut d);
        mock.add_deployment(d);
    }
    app.keys().reload().await.unwrap();
    let editor = app.editor();
    editor.open(Some(web.id.to_string()), None).await.unwrap();
    let shown: Vec<_> = keys_rows(&app, &key)
        .into_iter()
        .map(|(id, s)| (id, s.revoke, s.revoke_notes, s.revoke_action, s.action))
        .collect();
    let manual = Some(en("deployment-revoke-manual"));
    let expected = vec![
        (id(1), None, vec![], Some(RevokeAction::Revoke), None),
        (id(2), Some(en("deployment-source-external")), vec![], None, None),
        (id(3), Some(en("deployment-source-external")), vec![], None, None),
        (id(4), None, vec![], None, None),
        (
            id(5),
            Some(en("deployment-revoke-revoked")),
            vec![
                en("deployment-revoke-no-line"),
                en("deployment-revoke-by-confirmation"),
                en("deployment-revoke-still-accepted"),
            ],
            None,
            None,
        ),
        (id(6), manual.clone(), vec![en("deployment-revoke-ambiguous")], None, None),
        (id(7), Some(en("deployment-revoke-sent")), vec![], Some(RevokeAction::Resume), None),
        (id(8), manual.clone(), vec![en("deployment-revoke-target-changed")], None, None),
        (id(9), manual.clone(), vec![en("deployment-revoke-no-record")], None, None),
        (
            id(10),
            Some(en("deployment-revoke-kept")),
            vec![en("deployment-revoke-failed")],
            Some(RevokeAction::Revoke),
            None,
        ),
    ];
    assert_eq!(shown, expected);
    let editor_rows: Vec<_> = editor.state().deployments.into_iter().map(|row| (row.id, row.status)).collect();
    assert_eq!(editor_rows, keys_rows(&app, &key));

    let before = mock.deployments_for_connection(web.id).await.unwrap();
    for n in [2, 4, 5, 6, 8, 9] {
        assert!(app.keys().revoke(web.id.to_string(), id(n), false).await.is_err(), "{n}");
    }
    assert_eq!(revokes(&mock), vec![format!("{} manual=false", method::REVOKE); 6]);
    assert_eq!(mock.deployments_for_connection(web.id).await.unwrap(), before);
    app.keys().revoke(web.id.to_string(), id(7), false).await.unwrap();
    let resumed = stored(&mock, web.id, 7).await.unwrap();
    assert!(
        matches!(
            resumed.revoke,
            Some(RevokeStatus::Revoked {
                found: Found::Line,
                manual: false,
                ..
            })
        ),
        "{resumed:?}"
    );
    assert!(!app.keys().state().busy);
}

#[tokio::test]
async fn revocation_preserves_write_and_verify_and_excludes_revoked_records_from_counts() {
    let (app, mock, key, web) = setup().await;
    mock.add_deployment(record(&web, &key, 1));
    mock.add_deployment(Deployment {
        revoke: Some(RevokeStatus::Revoked {
            found: Found::Line,
            manual: false,
            server: ServerCheck::Refused,
        }),
        ..record(&web, &key, 2)
    });
    mock.add_deployment(Deployment {
        revoke: Some(RevokeStatus::Sent),
        ..record(&web, &key, 3)
    });
    let keys = app.keys();
    keys.reload().await.unwrap();
    assert_eq!(keys.state().keys[0].deployed, 1);
    keys.revoke(web.id.to_string(), id(1), false).await.unwrap();
    let d = stored(&mock, web.id, 1).await.unwrap();
    assert_eq!((d.write, d.verify), (WriteStatus::Written, VerifyStatus::Verified));
    assert_eq!(
        d.revoke,
        Some(RevokeStatus::Revoked {
            found: Found::Line,
            manual: false,
            server: ServerCheck::Refused,
        })
    );
    let (_, status) = keys_rows(&app, &key).into_iter().find(|(record, _)| *record == id(1)).unwrap();
    assert_eq!((status.revoke, status.revoke_action), (Some(en("deployment-revoke-revoked")), None));
    assert_eq!(keys.state().keys[0].deployed, 0);
}

#[tokio::test]
async fn revoke_needs_confirmation_offers_manual() {
    let (app, mock, key, web) = setup().await;
    mock.add_deployment(record(&web, &key, 1));
    let keys = app.keys();
    keys.reload().await.unwrap();
    assert!(keys.revoke(web.id.to_string(), id(1), true).await.is_err());
    assert_eq!(stored(&mock, web.id, 1).await.unwrap().revoke, None);

    mock.set_alternative(MockAlternative::Confirm);
    let asked = keys.revoke(web.id.to_string(), id(1), false).await;
    assert_eq!(
        asked,
        Err(AppError::AlternativeConfirm {
            message: en("error-key-revoke-confirm")
        })
    );
    assert_eq!(stored(&mock, web.id, 1).await.unwrap().revoke, None);
    keys.revoke(web.id.to_string(), id(1), true).await.unwrap();
    let d = stored(&mock, web.id, 1).await.unwrap();
    assert!(matches!(d.revoke, Some(RevokeStatus::Revoked { manual: true, .. })), "{d:?}");
    assert_eq!(
        revokes(&mock),
        [
            format!("{} manual=true", method::REVOKE),
            format!("{} manual=false", method::REVOKE),
            format!("{} manual=true", method::REVOKE)
        ]
    );

    mock.add_deployment(record(&web, &key, 2));
    keys.revoke(web.id.to_string(), id(2), false).await.unwrap_err();
    keys.revoke(web.id.to_string(), id(2), true).await.unwrap();
    mock.add_deployment(record(&web, &key, 3));
    assert!(keys.revoke(web.id.to_string(), id(3), true).await.is_err());

    for (alternative, text) in [
        (MockAlternative::Reject, "error-key-revoke-rejected"),
        (MockAlternative::Pass, "error-key-revoke-no-alternative"),
    ] {
        mock.set_alternative(alternative);
        if alternative == MockAlternative::Pass {
            let only = draft("web", "web.example", vec![AuthRef::Key(key.id)]);
            let profile = mock.connection(web.id).await.unwrap().unwrap();
            mock.save_connection(Some(web.id), only, Some(profile.edit_version), SecretChange::Keep, SecretChange::Keep)
                .await
                .unwrap();
        }
        let refused = keys.revoke(web.id.to_string(), id(3), false).await.unwrap_err();
        assert_eq!(refused.to_string(), en(text));
        assert_eq!(stored(&mock, web.id, 3).await.unwrap().revoke, None);
    }
    let rejected = Text::new("error-key-revoke-rejected");
    for (lang, words) in [("en", ["another login method", "manually"]), ("zh-Hans", ["其他登录方式", "手动移除"])] {
        let text = rejected.render(lang);
        assert!(words.iter().all(|word| text.contains(word)), "{lang}: {text}");
    }
}

#[tokio::test]
async fn revoke_in_use_elsewhere_lists_connections() {
    let (app, mock, key, web) = setup().await;
    let same = draft("web-admin", "web.example", vec![AuthRef::Agent, AuthRef::Key(key.id)]);
    mock.save_connection(None, same, None, SecretChange::Keep, SecretChange::Keep).await.unwrap();
    let mut other_user = draft("web-deploy", "web.example", vec![AuthRef::Key(key.id)]);
    other_user.user = "deploy".into();
    mock.save_connection(None, other_user, None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    mock.add_deployment(record(&web, &key, 1));
    let refused = app.keys().revoke(web.id.to_string(), id(1), false).await.unwrap_err();
    assert_eq!(refused.to_string(), "Also used by web-admin");
    assert_eq!(stored(&mock, web.id, 1).await.unwrap().revoke, None);
}

#[tokio::test]
async fn revoked_records_are_not_selected() {
    let (app, mock, key, web) = setup().await;
    let pending = |n, revoke| Deployment {
        verify: VerifyStatus::Pending,
        revoke,
        ..record(&web, &key, n)
    };
    mock.add_deployment(pending(1, Some(RevokeStatus::Sent)));
    mock.add_deployment(pending(
        2,
        Some(RevokeStatus::Revoked {
            found: Found::Line,
            manual: false,
            server: ServerCheck::Refused,
        }),
    ));
    let expected = rokan_core::ssh::DeployTarget {
        endpoint: Endpoint {
            host: web.host.clone(),
            port: 22,
        },
        user: "root".into(),
    };
    for n in [1, 2] {
        let verify = rokan_core::ssh::DeployRequest::Verify {
            id: Uuid::from_u128(1000 + n),
            expected: expected.clone(),
        };
        assert!(mock.deploy(web.id, key.id, verify).await.is_err());
        let d = stored(&mock, web.id, n).await.unwrap();
        assert!(mock.recheck(web.id, d.id, d.clone()).await.is_err());
    }
    let before = mock.calls().iter().filter(|call| *call == method::RECHECK).count();
    app.sessions().connect(web.id.to_string());
    settle(&app).await;
    mock.emit_session(0, SessionEvent::Bound(Line(7)));
    settle(&app).await;
    assert_eq!(mock.calls().iter().filter(|call| *call == method::RECHECK).count(), before);
    assert_eq!(stored(&mock, web.id, 1).await.unwrap().verify, VerifyStatus::Pending);
}

#[tokio::test]
async fn delete_checks_in_use_before_revoke() {
    let (app, mock, key, web) = setup().await;
    let user = add(&mock, "user", vec![AuthRef::Key(key.id)]).await;
    mock.add_deployment(record(&web, &key, 1));
    let keys = app.keys();
    keys.reload().await.unwrap();
    let refused = keys.delete(key.id.to_string(), Vec::new()).await.unwrap_err();
    assert!(matches!(&refused, AppError::Failed { message } if message.contains("user")), "{refused:?}");

    let mut bastion = draft("bastion", "bastion.example", vec![AuthRef::Agent]);
    bastion.jump = vec![web.id];
    mock.save_connection(None, bastion, None, SecretChange::Keep, SecretChange::Keep).await.unwrap();
    let hosts = app.hosts();
    hosts.reload().await.unwrap();
    let refused = hosts.delete(vec![user.id.to_string(), web.id.to_string()], Vec::new()).await.unwrap_err();
    assert_eq!(
        refused,
        AppError::Failed {
            message: "web: jump host of bastion".into()
        }
    );
    assert_eq!(mock.connections().await.unwrap().len(), 3);
    assert!(revokes(&mock).is_empty());
}

#[tokio::test]
async fn delete_connection_asks_to_revoke_first() {
    let (app, mock, key, web) = setup().await;
    let db = add(&mock, "db", vec![AuthRef::Agent]).await;
    let plain = add(&mock, "plain", vec![AuthRef::Agent]).await;
    mock.add_deployment(record(&web, &key, 1));
    mock.add_deployment(Deployment {
        revoke: Some(RevokeStatus::Sent),
        target: Endpoint {
            host: "old.example".into(),
            port: 22,
        },
        ..record(&db, &key, 2)
    });
    mock.add_deployment(Deployment {
        write: WriteStatus::AlreadyPresent,
        ..record(&plain, &key, 3)
    });
    let hosts = app.hosts();
    hosts.reload().await.unwrap();
    let asked = hosts
        .delete(vec![web.id.to_string(), db.id.to_string(), plain.id.to_string()], Vec::new())
        .await
        .unwrap_err();
    let AppError::RevokeFirst { message, targets } = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(message, "2 deployments not revoked");
    assert_eq!(
        targets,
        [
            RevokeTarget {
                connection: web.id.to_string(),
                deployment: id(1),
                label: "web · k · root@web.example:22".into(),
                manual_reason: None,
            },
            RevokeTarget {
                connection: db.id.to_string(),
                deployment: id(2),
                label: "db · k · root@old.example:22".into(),
                manual_reason: Some(en("deployment-revoke-target-changed")),
            },
        ]
    );
    assert_eq!(mock.connections().await.unwrap().len(), 3);
    assert!(!mock.calls().iter().any(|call| call == method::DELETE_CONNECTION));

    let editor = app.editor();
    editor.open(Some(web.id.to_string()), None).await.unwrap();
    let AppError::RevokeFirst { targets, .. } = editor.delete(Vec::new()).await.unwrap_err() else {
        panic!("the editor deleted without asking");
    };
    assert_eq!(targets.len(), 1);
    assert!(editor.state().open);
    let prompt = question(app.begin_delete(DeleteTarget::Hosts { ids: vec![db.id.to_string()] }).await, "delete-revoke");
    assert!(prompt.other.is_none());
    assert!(prompt.message.contains(&en("deployment-revoke-target-changed")));
    assert_eq!(app.answer_revoke(prompt.ticket, PromptAnswer::Action).await, RevokeStep::Done);
    assert!(revokes(&mock).is_empty());
    hosts.delete(vec![plain.id.to_string()], Vec::new()).await.unwrap();
    assert_eq!(mock.connections().await.unwrap().len(), 1);
}

#[tokio::test]
async fn deleting_a_key_requires_revocation_even_without_a_reload() {
    for case in ["before reload", "after reload"] {
        let (app, mock, key, web) = setup().await;
        mock.add_deployment(record(&web, &key, 1));
        let keys = app.keys();
        if case == "after reload" {
            keys.reload().await.unwrap();
        }
        let asked = keys.delete(key.id.to_string(), Vec::new()).await.unwrap_err();
        let AppError::RevokeFirst { message, targets } = asked else {
            panic!("{asked:?}");
        };
        assert_eq!(message, "1 deployment not revoked");
        assert_eq!(targets.iter().map(|t| t.deployment.clone()).collect::<Vec<_>>(), [id(1)]);
        assert_eq!(targets.len(), 1, "{case}");
        assert!(targets[0].manual_reason.is_none());
        assert_eq!(mock.keys().await.unwrap(), std::slice::from_ref(&key));
        if case == "before reload" {
            continue;
        }
        keys.revoke(targets[0].connection.clone(), targets[0].deployment.clone(), false).await.unwrap();
        keys.delete(key.id.to_string(), Vec::new()).await.unwrap();
        assert!(mock.keys().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn revoke_then_delete_stops_on_first_failure_and_keeps_objects() {
    let (app, mock, key, web) = setup().await;
    let db = add(&mock, "db", vec![AuthRef::Password]).await;
    mock.add_deployment(record(&web, &key, 1));
    mock.add_deployment(record(&db, &key, 2));
    let hosts = app.hosts();
    let ids = vec![web.id.to_string(), db.id.to_string()];
    let AppError::RevokeFirst { targets, .. } = hosts.delete(ids.clone(), Vec::new()).await.unwrap_err() else {
        panic!("no question");
    };
    let keys = app.keys();
    keys.revoke(targets[0].connection.clone(), targets[0].deployment.clone(), false).await.unwrap();
    mock.set_alternative(MockAlternative::Reject);
    assert!(keys.revoke(targets[1].connection.clone(), targets[1].deployment.clone(), false).await.is_err());
    let AppError::RevokeFirst { targets: left, .. } = hosts.delete(ids.clone(), Vec::new()).await.unwrap_err() else {
        panic!("deleted with a record not revoked");
    };
    assert_eq!(left, targets[1..]);
    assert_eq!(mock.connections().await.unwrap().len(), 2);

    mock.add_deployment(Deployment {
        revoke: Some(RevokeStatus::Kept(KeptReason::Ambiguous)),
        ..record(&db, &key, 3)
    });
    mock.set_alternative(MockAlternative::Pass);
    mock.set_revoke_result(RevokeStatus::Kept(KeptReason::Denied));
    let kept = keys.revoke(left[0].connection.clone(), left[0].deployment.clone(), false).await.unwrap_err();
    assert_eq!(kept.to_string(), "Not revoked: No write permission");
    hosts.delete(ids, Vec::new()).await.unwrap();
    assert!(mock.connections().await.unwrap().is_empty());
}

#[tokio::test]
async fn delete_local_only_keeps_server_lines_and_says_so() {
    let (app, mock, key, web) = setup().await;
    mock.add_deployment(record(&web, &key, 1));
    let hosts = app.hosts();
    let AppError::RevokeFirst { targets, .. } = hosts.delete(vec![web.id.to_string()], Vec::new()).await.unwrap_err() else {
        panic!("no question");
    };
    let keep: Vec<String> = targets.iter().map(|t| t.deployment.clone()).collect();
    mock.add_deployment(record(&web, &key, 2));
    let AppError::RevokeFirst { targets: again, .. } = hosts.delete(vec![web.id.to_string()], keep.clone()).await.unwrap_err() else {
        panic!("a record the answer did not cover was deleted");
    };
    assert_eq!(again.iter().map(|t| t.deployment.clone()).collect::<Vec<_>>(), [id(2)]);
    hosts.delete(vec![web.id.to_string()], vec![id(1), id(2)]).await.unwrap();
    assert!(mock.connections().await.unwrap().is_empty());
    assert!(revokes(&mock).is_empty());

    let keys = app.keys();
    let other = add(&mock, "other", vec![AuthRef::Agent]).await;
    mock.add_deployment(record(&other, &key, 3));
    keys.reload().await.unwrap();
    keys.delete(key.id.to_string(), vec![id(3)]).await.unwrap();
    assert!(mock.keys().await.unwrap().is_empty());
    assert_eq!(mock.deployments_for_connection(other.id).await.unwrap()[0].revoke, None);
    assert!(revokes(&mock).is_empty());
    for (lang, words) in [("en", "public keys on the hosts stay"), ("zh-Hans", "主机上的公钥保留")] {
        let text = Text::new("ui-delete-revoke-keeps").render(lang);
        assert!(text.contains(words), "{lang}: {text}");
    }
}

fn question(step: RevokeStep, identifier: &str) -> ActionPrompt {
    let RevokeStep::Ask { prompt } = step else { panic!("{step:?}") };
    assert_eq!(prompt.identifier, identifier);
    prompt
}

#[tokio::test]
async fn single_revoke_requires_a_fresh_explicit_manual_answer() {
    let (app, mock, key, web) = setup().await;
    mock.add_deployment(record(&web, &key, 1));
    mock.set_alternative(MockAlternative::Confirm);
    let start = || question(app.begin_revoke(web.id.to_string(), id(1), "web".into()), "deployment-revoke");
    let first = start();
    assert_eq!(app.answer_revoke(first.ticket, PromptAnswer::Cancel).await, RevokeStep::Cancelled);
    assert!(revokes(&mock).is_empty());
    for answer in [PromptAnswer::Cancel, PromptAnswer::Action] {
        let initial = start();
        let manual = question(app.answer_revoke(initial.ticket, PromptAnswer::Action).await, "deployment-revoke-manual");
        assert_eq!(app.answer_revoke(initial.ticket, PromptAnswer::Action).await, RevokeStep::Cancelled);
        let result = app.answer_revoke(manual.ticket, answer).await;
        assert_eq!(
            result,
            if answer == PromptAnswer::Cancel {
                RevokeStep::Cancelled
            } else {
                RevokeStep::Done
            }
        );
    }
    assert_eq!(revokes(&mock), [false, false, true].map(|manual| format!("{} manual={manual}", method::REVOKE)));
}

#[tokio::test]
async fn delete_answers_preserve_the_servers_or_recheck_after_revoking() {
    for answer in [PromptAnswer::Cancel, PromptAnswer::Other, PromptAnswer::Action] {
        let (app, mock, key, web) = setup().await;
        mock.add_deployment(record(&web, &key, 1));
        let target = DeleteTarget::Key { id: key.id.to_string() };
        let prompt = question(app.begin_delete(target).await, "delete-revoke");
        assert_eq!(prompt.other, Some(en("ui-delete-revoke-local-only")));
        let result = app.answer_revoke(prompt.ticket, answer).await;
        assert_eq!(
            result,
            if answer == PromptAnswer::Cancel {
                RevokeStep::Cancelled
            } else {
                RevokeStep::Done
            }
        );
        assert_eq!(mock.keys().await.unwrap().is_empty(), answer != PromptAnswer::Cancel);
        assert_eq!(revokes(&mock).len(), usize::from(answer == PromptAnswer::Action));
        assert_eq!(stored(&mock, web.id, 1).await.unwrap().revoke.is_some(), answer == PromptAnswer::Action);
    }
}

#[tokio::test]
async fn deletion_rechecks_new_deployments_after_the_last_manual_answer() {
    let (app, mock, key, web) = setup().await;
    mock.add_deployment(record(&web, &key, 1));
    mock.set_alternative(MockAlternative::Confirm);
    let target = DeleteTarget::Hosts { ids: vec![web.id.to_string()] };
    let initial = question(app.begin_delete(target).await, "delete-revoke");
    let manual = question(app.answer_revoke(initial.ticket, PromptAnswer::Action).await, "deployment-revoke-manual");
    mock.add_deployment(record(&web, &key, 2));
    assert!(matches!(
        app.answer_revoke(manual.ticket, PromptAnswer::Action).await,
        RevokeStep::Failed { .. }
    ));
    assert!(mock.connection(web.id).await.unwrap().is_some());
}

#[tokio::test]
async fn batch_stops_on_refusal_or_failure_and_lists_progress_in_order() {
    for (first, fail, by_key) in [
        (true, false, false),
        (false, false, false),
        (false, true, false),
        (false, false, true),
        (false, true, true),
    ] {
        let (app, mock, key, web) = setup().await;
        let db = add(&mock, "db", vec![AuthRef::Password]).await;
        mock.add_deployment(record(&web, &key, 1));
        mock.add_deployment(record(&db, &key, 2));
        mock.set_alternative(MockAlternative::Confirm);
        let target = if by_key {
            DeleteTarget::Key { id: key.id.to_string() }
        } else {
            DeleteTarget::Hosts {
                ids: vec![web.id.to_string(), db.id.to_string()],
            }
        };
        let initial = question(app.begin_delete(target).await, "delete-revoke");
        let labels: Vec<_> = initial.message.lines().skip(1).take(2).collect();
        let mut manual = question(app.answer_revoke(initial.ticket, PromptAnswer::Action).await, "deployment-revoke-manual");
        if !first {
            manual = question(app.answer_revoke(manual.ticket, PromptAnswer::Action).await, "deployment-revoke-manual");
        }
        let answer = if fail {
            mock.fail_next(method::REVOKE, crate::backend::BackendError::Unavailable);
            PromptAnswer::Action
        } else {
            PromptAnswer::Cancel
        };
        let stopped = app.answer_revoke(manual.ticket, answer).await;
        if first {
            assert_eq!(stopped, RevokeStep::Cancelled);
        } else {
            let RevokeStep::Failed { message } = stopped else { panic!("{stopped:?}") };
            let error = en(if fail { "error-unavailable" } else { "ui-delete-revoke-cancelled" });
            assert_eq!(
                message,
                format!(
                    "{}\n{}\n· {}\n{}\n· {}",
                    error,
                    en("ui-delete-revoke-done"),
                    labels[0],
                    en("ui-delete-revoke-remaining"),
                    labels[1]
                )
            );
        }
        if by_key {
            let mut order = vec![false, true, false];
            if fail {
                order.push(true);
            }
            assert_eq!(
                revokes(&mock),
                order
                    .into_iter()
                    .map(|manual| format!("{} manual={manual}", method::REVOKE))
                    .collect::<Vec<_>>()
            );
            assert!(!mock.calls().iter().any(|call| call == method::DELETE_KEY));
            assert_eq!(mock.keys().await.unwrap()[0].id, key.id);
        }
        assert_eq!(mock.connections().await.unwrap().len(), 2);
    }
}

#[tokio::test]
async fn editor_delete_is_bound_to_the_original_opening() {
    let (app, mock, key, web) = setup().await;
    mock.add_deployment(record(&web, &key, 1));
    let editor = app.editor();
    editor.open(Some(web.id.to_string()), None).await.unwrap();
    let prompt = question(app.begin_delete(DeleteTarget::Editor).await, "delete-revoke");
    editor.close();
    editor.open(Some(web.id.to_string()), None).await.unwrap();
    assert_eq!(app.answer_revoke(prompt.ticket, PromptAnswer::Other).await, RevokeStep::Cancelled);
    assert!(editor.state().open);
    assert!(mock.connection(web.id).await.unwrap().is_some());
}

#[tokio::test]
async fn lock_invalidates_the_initial_probe_and_each_outstanding_question() {
    let (app, mock, key, web) = setup().await;
    app.set_password(None, "a".into()).await.unwrap();
    mock.add_deployment(record(&web, &key, 1));
    let gate = mock.gate(method::DEPLOYMENTS_FOR_CONNECTION, 1);
    let target = DeleteTarget::Hosts { ids: vec![web.id.to_string()] };
    let deleting = tokio::spawn({
        let app = app.clone();
        async move { app.begin_delete(target).await }
    });
    gate.entered().await;
    let question = question(app.begin_revoke(web.id.to_string(), id(1), "web".into()), "deployment-revoke");
    app.lock().await;
    app.unlock("a".into()).await;
    gate.release();
    assert_eq!(deleting.await.unwrap(), RevokeStep::Cancelled);
    assert_eq!(app.answer_revoke(question.ticket, PromptAnswer::Action).await, RevokeStep::Cancelled);
    assert!(revokes(&mock).is_empty());
}
