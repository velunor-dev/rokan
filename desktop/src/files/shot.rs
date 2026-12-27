//! Mirrors ProbeShots.swift. Reuse the terminal split and feed for the permissions sheet.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
pub(crate) async fn connect(core: &Core, executor: &gpui_kit::BackgroundExecutor) -> Result<String, String> {
    let session = core.sessions().connect(rokan_app::backend::mock::SHOWCASE_HOSTS[0].into());
    let start = std::time::Instant::now();
    while !core
        .sessions()
        .state()
        .sessions
        .iter()
        .any(|v| v.id == session && v.status == rokan_app::sessions::SessionStatus::Connected)
    {
        if start.elapsed().as_secs() >= 8 {
            return Err("session timeout".into());
        }
        executor.timer(std::time::Duration::from_millis(10)).await;
    }
    Ok(session)
}
pub(crate) async fn seed_recent(core: &Core, session: String) -> Result<(), String> {
    let files = core.files();
    files.open(session.clone()).await.map_err(|e| e.to_string())?;
    let place = files.state(session.clone());
    let dir = std::env::temp_dir().join(format!("rokan-search-{}", std::process::id()));
    core.transfers()
        .download(
            session,
            place.path,
            place.visit,
            vec!["notes.txt".into(), "backup.tar.gz".into()],
            dir.to_string_lossy().into_owned(),
        )
        .await
        .map_err(|e| e.to_string())
}
pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if page == ShotPage::FilesPermissions {
        return crate::shot::prepare_existing(page, shell, w, cx);
    }
    let core = shell.read(cx).store.read(cx).core().clone();
    w.spawn(cx, async move |cx| {
        let executor = cx.background_executor().clone();
        let seeded = async { seed_recent(&core, connect(&core, &executor).await?).await };
        if let Err(e) = seeded.await {
            eprintln!("SHOT search-files: {e}");
            return;
        }
        for _ in 0..800 {
            if core
                .files()
                .search("/home/mock/".into())
                .iter()
                .filter(|r| r.kind == rokan_app::hosts::SearchKind::File && !r.size.is_empty())
                .count()
                >= 2
            {
                let _ = cx.update(|w, cx| {
                    shell.update(cx, |s, cx| s.show(Some(AppPage::Overview), w, cx));
                    crate::global_search::shot_query(w, cx);
                    page.after_transition(shell.read(cx).store.read(cx).theme().motion, w)
                });
                return;
            }
            executor.timer(std::time::Duration::from_millis(10)).await;
        }
        eprintln!("SHOT search-files: recent files timeout")
    })
    .detach()
}
pub(crate) fn permissions(store: Entity<Store>, w: &mut Window, cx: &mut App) {
    let files = store.read(cx).features.files.clone();
    files.update(cx, |s, cx| {
        s.refresh(cx);
        s.act(FileAction::Permissions, store, w, cx)
    })
}
