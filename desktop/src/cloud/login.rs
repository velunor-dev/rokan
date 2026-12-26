use super::*;
impl Form {
    pub(super) fn open(&self, ticket: u64, cx: &mut App) {
        let Some(url) = self.model.login_url(ticket) else { return };
        #[cfg(windows)]
        let registered = !self.store.read(cx).features.cloud.read(cx).real || crate::os::url_protocol::register().is_ok();
        #[cfg(not(windows))]
        let registered = true;
        let ok = registered && crate::os::open::browser(&url, cx).is_ok();
        self.model.login_opened(ticket, ok)
    }
    pub(super) fn login_fields(&self, snap: &CloudSnapshot, required: bool, theme: &Theme, cx: &Context<Self>) -> Fields {
        let mut fields = ui::vstack(theme.metrics.spacing[2]);
        let mut label = "ui-continue";
        let mut blocked = false;
        if snap.finishing_login {
            fields = fields.child(t("ui-cloud-finishing"));
            blocked = true
        } else if snap.timed_out {
            fields = fields.child(t("ui-cloud-timeout")).child(t("ui-cloud-timeout-note"));
            label = "ui-cloud-restart-login"
        } else if let Some(at) = snap.login_expires_at {
            label = "ui-cloud-reopen";
            fields = fields
                .child(t("ui-cloud-wait"))
                .when(snap.show_wait_note, |e| e.child(t("ui-cloud-wait-note")))
                .child(cloud_remaining(at, now()))
                .child(
                    button("cloud-copy-link", "ui-cloud-copy-link")
                        .icon(rokan_app::icons::Icon::Copy)
                        .on_click(cx.listener(|s, _, _, cx| s.copy(s.login.and_then(|ticket| s.model.login_url(ticket)), cx)))
                        .build(theme),
                );
        } else if required {
            fields = fields.child(t("ui-cloud-login-password")).child(ui::text_input(&self.password, theme).build());
            blocked = ui::input_is_empty(&self.password, cx)
        } else {
            fields = fields.child(t("ui-cloud-wait"))
        }
        ("ui-cloud-login-title", fields, label, blocked)
    }
}
