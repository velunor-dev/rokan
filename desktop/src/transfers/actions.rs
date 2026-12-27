//! Mirrors TransferActions.swift. Recheck the captured action before applying it.
use super::*;
use TransferAction::*;
pub(super) fn label(a: TransferAction) -> (&'static str, Icon) {
    match a {
        Resolve => ("ui-transfers-resolve", Icon::Warning),
        Pause => ("ui-transfers-action-pause", Icon::Pause),
        Resume => ("ui-transfers-action-resume", Icon::Play),
        Retry => ("ui-transfers-action-retry", Icon::ArrowClockwise),
        Remove => ("ui-transfers-action-remove", Icon::X),
        Prioritize => ("ui-transfers-action-prioritize", Icon::ArrowLineUp),
        Reveal => ("ui-transfers-action-reveal", Icon::Folder),
        CopyRemotePath => ("ui-transfers-action-copy-path", Icon::Copy),
    }
}
pub(super) fn perform(owner: &Entity<TransfersStore>, id: &str, a: TransferAction, cx: &mut App) {
    let m = owner.read(cx).model.clone();
    let id = id.to_owned();
    if !m.row(id.clone()).is_some_and(|r| r.actions.contains(&a)) {
        return;
    }
    match a {
        Resolve => m.show_conflict(id),
        Pause => m.pause(id),
        Resume => m.resume(id),
        Prioritize => m.prioritize(id),
        Remove => m.remove(id),
        Retry => owner.update(cx, |s, cx| {
            s.error.set(m.retry(id));
            cx.notify()
        }),
        Reveal => cx.reveal_path(std::path::Path::new(&m.local_path(id))),
        CopyRemotePath => ui::clipboard::copy(m.remote_path(id), cx),
    }
}
pub(super) fn buttons(owner: &Entity<TransfersStore>, r: &TransferRow, theme: &Theme) -> impl Iterator<Item = impl IntoElement> {
    r.actions.iter().filter(|a| **a != CopyRemotePath).map(move |&a| {
        let (key, g) = label(a);
        let owner = owner.clone();
        let id = r.id.clone();
        ui::icon_button(t(key), g, ui::IconButtonSize::Inline)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                perform(&owner, &id, a, cx)
            })
            .build(theme)
    })
}
pub(super) fn menu(owner: &Entity<TransfersStore>, r: &TransferRow) -> Vec<ui::MenuItem> {
    r.actions
        .iter()
        .map(|&a| {
            let id = r.id.clone();
            let owner = owner.clone();
            let (key, g) = label(a);
            let mut item = ui::MenuItem::new(t(key), g, move |_, cx| perform(&owner, &id, a, cx));
            item.destructive = a == Remove;
            item
        })
        .collect()
}
pub(super) fn bulk(s: &TransfersStore, theme: &Theme) -> impl IntoElement + use<> {
    let h = &s.header;
    let model = s.model.clone();
    let TransferBulk { resume, enabled } = transfer_bulk(h.pausable, h.paused);
    ui::button(
        t(if resume { "ui-transfers-resume-all" } else { "ui-transfers-pause-all" }),
        ui::ButtonKind::Secondary,
        ui::ControlSize::Regular,
    )
    .disabled(!enabled)
    .on_click(move |_, _, _| if resume { model.resume_all() } else { model.pause_all() })
    .build(theme)
}
