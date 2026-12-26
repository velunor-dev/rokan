use super::*;
use rokan_app::app::{restore_expires, restore_visible};
pub(crate) struct Notice {
    record: Option<(String, u64, bool)>,
    error: Option<String>,
}
impl Notice {
    pub(crate) fn load(core: &Core) -> Self {
        Self {
            record: core.restore_record().and_then(|r| {
                let source = crate::cloud::time(r.created);
                let source = r.device.as_ref().map(|d| format!("{d} · {source}")).unwrap_or(source);
                let data = (source, restore_expires(r.at), r.undo.is_some());
                restore_visible(r, now()).then_some(data)
            }),
            error: None,
        }
    }
    pub(crate) fn banner(&self, s: &Store, cx: &Context<crate::cloud::account::Account>) -> Option<Div> {
        let (source, _, undo) = self.record.as_ref().filter(|r| now() < r.1)?;
        let theme = s.theme();
        let core = s.core().clone();

        Some(
            ui::hstack(theme.metrics.spacing[2])
                .child(
                    ui::vstack(theme.metrics.spacing[2])
                        .flex_1()
                        .child(crate::overview::arg("ui-cloud-restored", "source", source.clone()))
                        .when(*undo, |e| e.child(t("ui-cloud-saved")))
                        .children(self.error.clone().map(|e| ui::error_text("restore-dismiss-error", e, theme))),
                )
                .when(*undo, |e| {
                    e.child(
                        button("restore-undo", "ui-cloud-undo")
                            .on_click(move |_, _, _| core.inspect_undo())
                            .build(theme),
                    )
                })
                .child(
                    button("restore-dismiss", "ui-cloud-dismiss")
                        .on_click(cx.listener(|a, _, _, cx| {
                            match a.store.read(cx).core().dismiss_restore_record() {
                                Ok(()) => a.notice.record = None,
                                Err(e) => a.notice.error = Some(e.to_string()),
                            }
                            cx.notify()
                        }))
                        .build(theme),
                ),
        )
    }
}
