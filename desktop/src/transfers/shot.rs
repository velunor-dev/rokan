//! Mirrors ProbeShots.swift. Let the live transfer build its actual speed history.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
pub fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    w.spawn(cx, async move |cx| {
        if !core.mock_overview().await {
            return;
        }
        let mut selected = false;
        for _ in 0..300 {
            let Ok(ready) = cx.update(|w, cx| {
                let tr = store.read(cx).features.transfers.read(cx);
                if !selected
                    && tr.header.running == 2
                    && let Some(id) = tr.row(Some(TransferList::Page), 0, |r| r.id.clone())
                {
                    tr.model.select(Some(id));
                    selected = true;
                    shell.update(cx, |s, cx| s.show(Some(AppPage::Transfers), w, cx));
                    return false;
                }
                if page == ShotPage::Transfers
                    && tr.header.selected.is_some()
                    && let Some(dock) = shell.read(cx).dock().cloned()
                    && dock.read(cx).open(w, cx)[Dock::Trailing as usize] == Some(true)
                {
                    dock.update(cx, |d, cx| d.toggle(Dock::Trailing, w, cx));
                    return false;
                }
                selected
                    && tr
                        .header
                        .selected
                        .clone()
                        .and_then(|id| tr.model.row(id))
                        .is_some_and(|r| r.rates.iter().flatten().count() >= 15)
            }) else {
                return;
            };
            if ready {
                let _ = cx.update(|w, _| page.ready(w));
                return;
            }
            cx.background_executor().timer(std::time::Duration::from_millis(100)).await
        }
        eprintln!("SHOT transfers: speed history timeout")
    })
    .detach()
}
