//! Mirrors the forwards case in Rokan/ProbeShots.swift.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{app::App as Core, backend::mock::MockForwardStep};
use std::time::Duration;

pub fn prepare(_: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    let core = shell.read(cx).store.read(cx).core().clone();
    shell.update(cx, |s, cx| s.show(Some(AppPage::Forwards), window, cx));
    window
        .spawn(cx, async move |cx| {
            if let Err(e) = traffic(core, 20, Some(18), cx).await {
                eprintln!("SHOT forwards: {e}")
            }
        })
        .detach()
}

pub(crate) async fn traffic(core: Arc<Core>, seconds: u64, ready_at: Option<u64>, cx: &gpui_kit::AsyncWindowContext) -> Result<(), String> {
    let model = core.forwards();
    let deadline = std::time::Instant::now() + Duration::from_secs(8);
    while model.state().loading {
        if std::time::Instant::now() >= deadline {
            return Err("timed out loading showcase rules".into());
        }
        cx.background_executor().timer(Duration::from_millis(10)).await;
    }
    model.set_sort("name".into(), true).await.map_err(|e| e.to_string())?;
    let ids = model.state().rows.into_iter().take(2).map(|r| r.id).collect::<Vec<_>>();
    if ids.len() != 2 {
        return Err("missing showcase rules".into());
    }
    for id in &ids {
        model.start(id.clone()).await.map_err(|e| e.to_string())?
    }
    model.select(Listing::Page, Some(ids[0].clone()));
    let mut bytes = [(0, 0); 2];
    for second in 0..seconds {
        for (index, id) in ids.iter().enumerate() {
            let wave = (second * 7 + index as u64 * 3) % 11;
            let (sent, received) = &mut bytes[index];
            *sent += 4000 + wave * 600;
            *received += 60000 + wave * 9000;
            if !core.mock_forward_step(
                id.clone(),
                MockForwardStep::Traffic {
                    open: 3,
                    total: 5,
                    sent: *sent,
                    received: *received,
                },
            ) {
                return Err("mock forward stopped".into());
            }
        }
        cx.background_executor().timer(Duration::from_secs(1)).await;
        if ready_at == Some(second + 1) {
            let _ = cx.clone().update(|w, _| ShotPage::Forwards.ready(w));
        }
    }
    Ok(())
}
