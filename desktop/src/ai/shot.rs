//! Mirrors the AI cases of Rokan/ProbeShots.swift. The pages of desktops add the Windows hosts of the mock scene, a key
//! that may view their desktops and the calls of the board.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::backend::mock::MockDesktopScene;
use std::time::{Duration, Instant};
pub fn prepare(page: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let model = core.ai();
    let section = match page {
        ShotPage::AiCalls | ShotPage::AiCallsDesktop => AiSection::Calls,
        ShotPage::AiClients => AiSection::Clients,
        ShotPage::AiSecrets | ShotPage::AiSecretEdit | ShotPage::AiSecretImported => AiSection::Secrets,
        _ => AiSection::Keys,
    };
    window
        .spawn(cx, async move |cx| {
            if section != AiSection::Secrets && model.configure_mcp(true, model.servers().mcp_port).wait().await.is_err() {
                return;
            }
            model.select_section(section);
            if cx.update(|w, cx| shell.update(cx, |s, cx| s.show(Some(AppPage::Ai), w, cx))).is_err() {
                return;
            }
            let mut viewer = None;
            if page.name().contains("desktop") {
                if core.mock_desktops(MockDesktopScene::Mixed).await.is_some() {
                    viewer = core.mock_desktop_calls();
                }
                if viewer.is_none() || model.reload(false).wait().await.is_err() {
                    eprintln!("SHOT {}: mock desktops failed", page.name());
                    return;
                }
            }
            let keys = 4 + usize::from(viewer.is_some());
            let deadline = Instant::now() + Duration::from_secs(8);
            while model.catalog().keys.len() != keys || model.state().count == 0 || model.state().selected_secret.is_none() {
                if Instant::now() >= deadline {
                    eprintln!("SHOT AI: missing showcase data");
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(10)).await;
            }
            match page {
                ShotPage::AiKeys => model.select_key(model.catalog().keys.into_iter().find(|r| matches!(r.scope, Scope::Groups { .. })).map(|r| r.id)),
                ShotPage::AiKeyDesktopDetail => model.select_key(viewer.clone()),
                ShotPage::AiKeyDesktop | ShotPage::AiKeyDesktopReadOnly => {
                    model.select_key(viewer.clone());
                    model.edit_key(model.state().selected);
                    let _ = cx.update(|w, cx| {
                        if let Some(view) = sheets::present(store, model.state().presentation, None, w, cx)
                            && page == ShotPage::AiKeyDesktopReadOnly
                        {
                            view.update(cx, |s, cx| s.permit(Tier::ReadOnly, cx))
                        }
                    });
                }
                ShotPage::AiSecretEdit | ShotPage::AiSecretImported => {
                    if let Some(request) = model.preview_secret(model.begin_editor(), "/home/mock/project/sample.env".into())
                        && let Ok(result) = request.wait().await
                    {
                        let _ = cx.update(|w, cx| {
                            if let Some(view) = secret_form::present(store, result, w, cx) {
                                model.accept_import();
                                view.update(cx, |s, cx| {
                                    ui::fill_input(&s.name, "production", w, cx);
                                    if let Some(d) = &mut s.secret {
                                        d.platform = SecretPlatform::Cloudflare
                                    }
                                    if page == ShotPage::AiSecretImported {
                                        s.reply(true, w, cx)
                                    }
                                    cx.notify()
                                })
                            }
                        });
                    }
                }
                ShotPage::AiKeyCreated => {
                    let Some(host) = core.hosts().command_targets().into_iter().next() else {
                        return;
                    };
                    model.edit_key(None);
                    let ticket = model.state().presentation;
                    let draft = KeyDraftInput {
                        name: "Claude Code".into(),
                        tier: Tier::ReadOnly,
                        desktop: DesktopTier::None,
                        scope: Scope::Connections { ids: vec![host.id] },
                        expires_at: None,
                        secret_ids: vec![],
                    };
                    if let Some(request) = model.save_key(ticket, None, draft)
                        && let Ok(AiResult::Created { ticket, key }) = request.wait().await
                    {
                        let _ = cx.update(|w, cx| {
                            if let Some(view) = sheets::present(store, ticket, None, w, cx) {
                                view.update(cx, |s, cx| {
                                    s.created = Some(key);
                                    cx.notify()
                                })
                            }
                        });
                    }
                }
                _ => {}
            }
            while Instant::now() < deadline {
                let Ok(prepared) = cx.update(|w, cx| {
                    let shell = shell.read(cx);
                    let store = shell.store.read(cx);
                    let state = &store.features.ai.read(cx).state;
                    if state.section != section || state.count == 0 {
                        return false;
                    }
                    let prepared = match page {
                        ShotPage::AiKeys => state.selected.as_ref().is_some_and(|key| matches!(key.scope, Scope::Groups { .. })),
                        ShotPage::AiKeyDesktop | ShotPage::AiKeyDesktopReadOnly => shell.sheet.is_some() && state.selection == viewer,
                        ShotPage::AiKeyDesktopDetail => state.selection == viewer,
                        ShotPage::AiCallsDesktop => state.count == 8,
                        ShotPage::AiKeyCreated => shell
                            .sheet
                            .as_ref()
                            .is_some_and(|view| view.clone().downcast::<sheets::Sheet>().is_ok_and(|s| s.read(cx).created.is_some())),
                        ShotPage::AiSecretEdit => shell.sheet.is_some() && state.sheet == Some(AiSheet::Secret),
                        ShotPage::AiSecretImported => {
                            shell.sheet.is_none() && state.imported_path.is_some() && state.selected_secret.as_ref().is_some_and(|r| r.name == "production")
                        }
                        ShotPage::AiSecrets => state.selected_secret.is_some(),
                        _ => true,
                    };
                    if prepared {
                        page.after_transition(store.theme().motion, w);
                    }
                    prepared
                }) else {
                    return;
                };
                if prepared {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(10)).await;
            }
            eprintln!("SHOT {page:?}: timed out preparing AI view");
        })
        .detach()
}
