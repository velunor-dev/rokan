use super::*;
impl Form {
    pub(super) fn paired(&mut self, pairing: DevicePairing, text: &str) {
        self.qr = ui::qr::Qr::new(text);
        self.pairing = Some(pairing)
    }
    pub(super) fn device_fields(&self, w: &Window, required: bool, theme: &Theme, cx: &Context<Self>) -> Fields {
        let mut fields = ui::vstack(theme.metrics.spacing[2]);
        if let Some(p) = &self.pairing {
            let m = &theme.metrics;
            let field = |value: &str, key, size| {
                ui::vstack(m.spacing[1])
                    .child(
                        div()
                            .font_family(theme.terminal_family.clone())
                            .text_size(px(size))
                            .line_height(px(size + m.spacing[0]))
                            .font_weight(ui::SEMIBOLD)
                            .text_color(theme.color(TextEmphasis))
                            .child(value.to_owned()),
                    )
                    .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(t(key)))
            };
            let code = ui::vstack(m.spacing[3])
                .flex_1()
                .min_w_0()
                .child(field(&p.number, "ui-cloud-number", m.spacing[4]))
                .child(field(&p.key, "ui-cloud-key", m.title));
            fields = fields
                .gap(px(m.spacing[4]))
                .child(t("ui-cloud-pair-note"))
                .child(
                    ui::hstack(m.spacing[4])
                        .children(self.qr.as_ref().map(|qr| {
                            div()
                                .id("cloud-qr")
                                .role(gpui_kit::Role::Image)
                                .aria_label(t("ui-cloud-qr"))
                                .debug_selector(|| "cloud-qr".into())
                                .flex_none()
                                .child(qr.draw_sized(theme, w, Some(m.h40 * 3. + m.spacing[0])))
                        }))
                        .child(code),
                )
                .child(div().text_color(theme.color(TextTertiary)).text_size(px(m.caption)).child(arg(
                    "ui-cloud-remaining",
                    "time",
                    cloud_remaining(p.expires, now()),
                )));
            return ("ui-cloud-add", fields, "ui-done", false);
        }
        if required {
            fields = fields.child(t("ui-cloud-pair-password")).child(ui::text_input(&self.password, theme).build())
        }
        ("ui-cloud-add", fields, "ui-continue", required && ui::input_is_empty(&self.password, cx))
    }
}
