use super::*;
pub fn pending(s: &Store, _: &Window, _: &App) -> Div {
    let theme = s.theme();
    let core = s.core().clone();
    ui::vstack(theme.metrics.spacing[2])
        .size_full()
        .items_center()
        .justify_center()
        .child(div().text_size(px(theme.metrics.title)).child(t("ui-backup-pending-title")))
        .child(t("ui-backup-pending-note"))
        .children(s.restore.problem.as_ref().map(|e| ui::error_text("pending-restore-error", e.clone(), theme)))
        .child(
            ui::hstack(theme.metrics.spacing[2])
                .child(
                    button("pending-cancel", "ui-backup-pending-cancel")
                        .disabled(s.restore.busy)
                        .on_click(move |_, _, _| core.cancel_pending())
                        .build(theme),
                )
                .child(
                    ui::button(t("ui-backup-pending-quit"), Primary, Regular)
                        .id("pending-quit")
                        .disabled(s.restore.busy)
                        .on_click(|_, w, cx| crate::quit::request(w, cx))
                        .build(theme),
                ),
        )
}
