use super::*;
use crate::app::AppError;
use crate::backend::mock::{MockScenario, method};
use crate::editor::EditorField;
use crate::testing::{add, agree, cover, make};
use rokan_core::access::Scope;
use rokan_core::connections::AuthRef;

#[tokio::test]
async fn a_covered_group_takes_no_hosts_unasked() {
    for (edits, write) in [(true, method::SAVE_CONNECTION), (false, method::MOVE_CONNECTIONS)] {
        let (app, mock, _rec) = make(MockScenario::FirstRun).await;
        let ops = mock.create_group(None, "ops".into()).await.unwrap().id;
        let web = mock.create_group(Some(ops), "web".into()).await.unwrap().id;
        let key = cover(&mock, "Codex", ops).await;
        let id = add(&mock, "a", vec![AuthRef::Agent]).await.id;
        let editor = app.editor();
        editor.open(Some(id.to_string()), None).await.unwrap();
        editor.set_text(EditorField::Group, web.to_string());
        let written = mock.count(write);
        let attempt = async |approval| {
            if edits {
                editor.save(approval).await.map(drop)
            } else {
                app.hosts().move_to_group(vec![id.to_string()], Some(web.to_string()), approval).await
            }
        };
        let refused = async |approval| {
            let result = attempt(approval).await;
            assert!(
                matches!(&result, Err(AppError::Unapproved { group, .. }) if *group == web.to_string()),
                "{result:?}"
            );
            assert_eq!(mock.count(write), written);
        };
        refused(None).await;
        refused(agree(&app, ops).await).await;
        for (tier, desktop, expires) in [
            (Tier::Full, DesktopTier::None, None),
            (Tier::Full, DesktopTier::Control, None),
            (Tier::Full, DesktopTier::Control, Some(i64::MAX)),
        ] {
            let agreed = agree(&app, web).await;
            let scope = Scope::Groups(vec![ops]);
            mock.update_access_key(key, "Codex".into(), tier, desktop, scope, expires, vec![])
                .await
                .unwrap();
            refused(agreed).await;
        }
        let agreed = agree(&app, web).await;
        cover(&mock, "Newcomer", web).await;
        refused(agreed).await;
        let agreed = agree(&app, web).await;
        mock.revoke_access_key(key).await.unwrap();
        attempt(agreed).await.unwrap();
        assert_eq!(mock.count(write), written + 1);
        assert_eq!(mock.connection(id).await.unwrap().unwrap().group, Some(web));
        assert!(editor.state().errors.is_empty());
    }
}

#[tokio::test]
async fn a_host_that_stays_in_its_group_is_saved_unasked() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let ops = mock.create_group(None, "ops".into()).await.unwrap().id;
    let id = add(&mock, "a", vec![AuthRef::Agent]).await.id;
    mock.move_connections(vec![id], Some(ops)).await.unwrap();
    cover(&mock, "Codex", ops).await;
    let editor = app.editor();
    editor.open(Some(id.to_string()), None).await.unwrap();
    editor.set_text(EditorField::Name, "b".into());
    editor.save(None).await.unwrap();
}
