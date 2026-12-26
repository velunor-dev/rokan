//! Mirrors Rokan/ProbeShots.swift processBars. The performance probe uses the same layout and session.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{
    app::{App as Core, AppPage},
    layout::{LayoutEdit, PanelSlot, move_panel, settled},
    sessions::SessionTarget,
};

pub async fn setup(core: &Core) -> Result<String, String> {
    if !core.mock_overview().await {
        return Err("mock overview failed".into());
    }
    let sessions = core.sessions();
    let row = sessions.state().sessions.into_iter().find(|s| s.notice.is_some()).ok_or("missing mock host")?;
    let SessionTarget::Ssh { connection, .. } = row.target else {
        return Err("missing SSH session".into());
    };
    sessions.focus(row.id);
    arrange(core).await?;
    Ok(connection)
}
pub(crate) async fn arrange(core: &Core) -> Result<(), String> {
    let layout = settled(
        None,
        vec![PanelSlot {
            id: "processes".into(),
            dock: Dock::Trailing,
        }],
    );
    let layout = move_panel(layout, "processes".into(), Dock::Bottom);
    core.settings()
        .edit_layout("terminal".into(), vec![], LayoutEdit::Replace { layout })
        .wait()
        .await
        .map_err(|e| e.to_string())
}
pub fn show(shell: &Entity<Shell>, w: &mut Window, cx: &mut App) {
    shell.update(cx, |s, cx| {
        s.show(Some(AppPage::Terminal), w, cx);
        if let Some(dock) = s.dock() {
            dock.update(cx, |d, cx| {
                d.maximized = true;
                cx.notify()
            })
        }
    })
}
pub fn ready(s: &Store, id: &str, cx: &App) -> bool {
    let p = s.features.processes.read(cx);
    if p.snapshot.connection.as_deref() != Some(id) {
        return false;
    }
    if p.rows.first().is_none_or(|r| r.cpu_permille.is_none()) {
        let monitor = s.features.monitor.read(cx);
        let usage = if id == monitor.local {
            monitor.summary.local_usage.as_ref()
        } else {
            monitor.usage.get(id)
        };
        if usage.is_some_and(|u| u.memory.is_some()) {
            s.core().mock_prime_processes(id);
        }
        return false;
    }
    p.snapshot.status == ProcessesStatus::Live
        && p.snapshot.sort.column == "cpu"
        && !p.snapshot.sort.ascending
        && p.rows.len() >= 6
        && p.rows.len() == p.snapshot.shown as usize
        && p.summary(id) == &p.rows[..3]
        && p.rows.windows(2).all(|pair| pair[0].cpu_permille >= pair[1].cpu_permille)
        && p.rows.iter().enumerate().all(|(i, row)| {
            row.cpu_permille.is_some() && !row.cpu.is_empty() && row.memory_permille.is_some() && p.with_row(i as u32, |cached| cached == row) == Some(true)
        })
}
pub fn prepare(page: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    let name = page.name();
    let root = shell.read(cx).store.clone();
    let core = root.read(cx).core().clone();
    let motion = root.read(cx).theme().motion;
    window
        .spawn(cx, async move |cx| {
            let id = match setup(&core).await {
                Ok(id) => id,
                Err(e) => {
                    eprintln!("SHOT {name}: {e}");
                    return;
                }
            };
            if cx.update(|w, cx| show(&shell, w, cx)).is_err() {
                return;
            }
            for _ in 0..1000 {
                let Ok(done) = cx.update(|_, cx| ready(root.read(cx), &id, cx)) else {
                    return;
                };
                if done {
                    let _ = cx.update(|w, _| page.after_transition(motion, w));
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(10)).await
            }
            eprintln!("SHOT {name}: process samples timed out")
        })
        .detach()
}
