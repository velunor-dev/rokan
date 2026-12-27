//! Decode the selected raster off the UI thread. Core scan tickets reject late results.
use super::*;
use gpui_kit::{Image, ImageFormat, SvgRenderer};
use rokan_app::app::{CountField, RestorePreview};

pub(crate) fn scan(path: &std::path::Path, renderer: SvgRenderer) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut data = Vec::new();
    const LIMIT: u64 = 32 * 1024 * 1024;
    file.take(LIMIT + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > LIMIT {
        return None;
    }
    decode(data, renderer)
}
pub(super) fn decode(data: Vec<u8>, renderer: SvgRenderer) -> Option<String> {
    let format = if data.starts_with(b"\x89PNG") {
        ImageFormat::Png
    } else if data.starts_with(&[255, 216]) {
        ImageFormat::Jpeg
    } else if data.starts_with(b"BM") {
        ImageFormat::Bmp
    } else if data.starts_with(b"RIFF") {
        ImageFormat::Webp
    } else {
        return None;
    };
    let image = Image::from_bytes(format, data).to_image_data(renderer).ok()?;
    let size = image.size(0);
    let (w, h) = (size.width.0 as usize, size.height.0 as usize);
    let buf = image.as_bytes(0)?;
    let mut qr = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let i = (x + w * y) * 4;
        ((u16::from(buf[i]) + 2 * u16::from(buf[i + 1]) + u16::from(buf[i + 2])) / 4) as u8
    });
    qr.detect_grids().into_iter().find_map(|grid| grid.decode().ok().map(|(_, text)| text))
}
pub(super) fn label(b: &CloudBackup, theme: &Theme) -> Div {
    ui::vstack(theme.metrics.spacing[0])
        .text_size(px(theme.metrics.body))
        .line_height(px(theme.metrics.spacing[3]))
        .flex_1()
        .child(
            ui::hstack(theme.metrics.spacing[2])
                .child(div().font_weight(ui::MEDIUM).text_color(theme.color(TextEmphasis)).child(time(b.created)))
                .when(b.needs_old_words, |e| {
                    e.child(
                        div()
                            .text_color(theme.color(StatusWarn))
                            .bg(theme.color(Control))
                            .rounded(px(theme.metrics.radius_mark))
                            .px(px(theme.metrics.spacing[1]))
                            .text_size(px(theme.metrics.caption))
                            .child(t("ui-cloud-old-key")),
                    )
                }),
        )
        .child(
            div()
                .text_size(px(theme.metrics.caption))
                .text_color(theme.color(TextTertiary))
                .child(format!("{} · {}", b.device, file_bytes(b.size))),
        )
}
impl Form {
    pub(super) fn restore_fields(&mut self, snap: &CloudSnapshot, theme: &Theme, cx: &Context<Self>) -> Fields {
        let mut fields = ui::vstack(theme.metrics.spacing[4]);
        if snap.restore_action == RestoreAction::RetrySignOut {
            return ("ui-cloud-restore", fields, "ui-cloud-retry-signout", snap.signing_out);
        }
        if snap.restore_action == RestoreAction::Login {
            return ("ui-cloud-restore", fields.child(t("ui-cloud-expired")), "ui-cloud-sign-in-again", false);
        }
        if let Some(email) = snap.signed_in.as_ref() {
            fields = fields.child(
                ui::hstack(theme.metrics.spacing[2])
                    .child(div().flex_1().child(arg("ui-cloud-owner", "email", email.clone())))
                    .child(
                        ui::button(t("ui-cloud-switch-account"), ui::ButtonKind::Text, Regular)
                            .id("cloud-switch")
                            .disabled(snap.working || snap.signing_out)
                            .on_click(cx.listener(|s, _, _, _| {
                                s.model.sign_out();
                            }))
                            .build(theme),
                    ),
            );
        }
        let rows = || snap.backups.iter().chain(&snap.other_vaults);
        if !rows().any(|b| Some(b) == self.choice.as_ref()) {
            self.choice = rows().next().cloned()
        }
        let mut list = ui::vstack(theme.metrics.separator)
            .rounded(px(theme.metrics.radius_panel))
            .overflow_hidden()
            .bg(theme.color(Separator))
            .border(px(theme.metrics.separator))
            .border_color(theme.color(Separator));
        if self.choice.is_none() {
            list = list.child(t("ui-cloud-empty"));
        }
        for (i, b) in rows().enumerate() {
            let selected = self.choice.as_ref() == Some(b);
            let choice = b.clone();
            let icon = if selected {
                rokan_app::icons::Icon::RadioButtonFill
            } else {
                rokan_app::icons::Icon::Circle
            };
            let item = ui::control(
                ("cloud-choice", i),
                format!("{} · {} · {}", time(b.created), b.device, file_bytes(b.size)),
                theme,
            )
            .selected(selected)
            .disabled(snap.working)
            .min_h(px(theme.metrics.h56))
            .w_full()
            .px(px(theme.metrics.spacing[3]))
            .bg(theme.color(Panel));
            let item = ui::selectable(item, selected, ui::RowKind::Table, theme)
                .child(
                    ui::hstack(theme.metrics.spacing[3])
                        .w_full()
                        .child(crate::icons::icon(icon, px(theme.metrics.icon), theme.color(TextSecondary)))
                        .child(label(b, theme)),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.choice = Some(choice.clone());
                    cx.notify()
                }));
            list = list.child(item);
        }
        ("ui-cloud-restore", fields.child(list), "ui-continue", self.choice.is_none())
    }
}
pub(crate) fn preview(p: &RestorePreview, s: &Store, plan: &rokan_app::app::RestorePlan, cx: &App) -> Div {
    let theme = s.theme();
    let b = p.backup;
    let mut fields = ui::vstack(theme.metrics.spacing[2]).child(format!("{} · {}", p.device, file_bytes(p.size)));
    let cell = |label: String| div().flex_1().child(label);
    fields = fields.child(
        ui::hstack(theme.metrics.spacing[2])
            .child(cell(String::new()))
            .child(cell(t("ui-cloud-in-backup")))
            .when(p.current.is_some(), |e| e.child(cell(t("ui-cloud-on-mac")))),
    );
    for (key, field, value, current) in [
        ("ui-cloud-hosts", CountField::Hosts, b.hosts, p.current.map(|c| c.hosts)),
        ("ui-cloud-keys", CountField::Keys, b.keys, p.current.map(|c| c.keys)),
        ("ui-cloud-secrets", CountField::Secrets, b.secrets, p.current.map(|c| c.secrets)),
        ("ui-cloud-commands", CountField::Commands, b.commands, p.current.map(|c| c.commands)),
        ("ui-nav-costs", CountField::Costs, b.costs, p.current.map(|c| c.costs)),
    ] {
        fields = fields.child(
            ui::hstack(theme.metrics.spacing[2])
                .child(cell(t(key)))
                .child(cell(value.to_string()).when(p.changed.contains(&field), |e| e.text_color(theme.color(TextEmphasis))))
                .children(current.map(|v| cell(v.to_string()))),
        )
    }
    fields.child(t(&plan.info)).children(notice(s, plan, cx))
}
pub(crate) fn notice(s: &Store, plan: &rokan_app::app::RestorePlan, cx: &App) -> impl Iterator<Item = String> {
    let snap = &s.features.cloud.read(cx).snapshot;
    let account = snap.account_active.then(|| t("ui-cloud-restart-account"));
    [account, plan.undo_words.then(|| t("ui-cloud-undo-words"))].into_iter().flatten()
}
