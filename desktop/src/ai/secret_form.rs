//! Mirrors AiSecretDraft and RokanViews/Ai/AiSecretSheets.swift. A preview
//! displays names only. Values stay in masked inputs until taken for submission.
use super::*;
use base::input::InputState;
use sheets::{Sheet, input};
const PLATFORMS: [SecretPlatform; 5] = [
    SecretPlatform::Cloudflare,
    SecretPlatform::Aws,
    SecretPlatform::Spaceship,
    SecretPlatform::Github,
    SecretPlatform::Other,
];
pub(super) struct Draft {
    pub id: Option<String>,
    pub platform: SecretPlatform,
    note: Entity<InputState>,
    path: Option<String>,
    cleared: HashSet<gpui_kit::EntityId>,
    pub fields: Vec<(Entity<InputState>, Entity<InputState>)>,
}
pub(super) fn variable(var: SecretVar, w: &mut Window, cx: &mut Context<Sheet>) -> (Entity<InputState>, Entity<InputState>) {
    (
        input("ui-ai-secret-var-name", var.name, false, w, cx),
        input("ui-ai-secret-value", var.value, true, w, cx),
    )
}
pub fn preview(store: Entity<Store>, path: String, w: &mut Window, cx: &mut App) {
    let model = store.read(cx).core().ai();
    if let Some(request) = model.preview_secret(model.begin_editor(), path) {
        sheets::open(store, request, w, cx)
    }
}
pub fn present(store: Entity<Store>, result: AiResult, w: &mut Window, cx: &mut App) -> Option<Entity<Sheet>> {
    let AiResult::Draft { ticket, row, vars, source } = result else { return None };
    let view = sheets::present(store, ticket, None, w, cx)?;
    view.update(cx, |s, cx| {
        s.name = input("ui-ai-secret-name", row.as_ref().map(|r| r.name.clone()).unwrap_or_default(), false, w, cx);
        s.secret = Some(Draft {
            id: row.as_ref().map(|r| r.id.clone()),
            platform: row.as_ref().map_or(SecretPlatform::Other, |r| r.platform),
            note: input("ui-ai-secret-note", row.map(|r| r.note).unwrap_or_default(), false, w, cx),
            cleared: HashSet::new(),
            fields: vars.into_iter().map(|v| variable(v, w, cx)).collect(),
            path: source.map(|s| s.path()),
        });
        cx.notify()
    });
    Some(view)
}
impl Draft {
    pub fn clear(&self, w: &mut Window, cx: &mut App) {
        for (_, field) in &self.fields {
            ui::fill_input(field, "", w, cx)
        }
    }
    pub fn check(&self, name: &Entity<InputState>, cx: &App) -> SecretCheck {
        let mut check = secret_check(
            ui::input_value(name, cx).to_string(),
            self.fields.iter().map(|(k, _)| ui::input_value(k, cx).to_string()).collect(),
        );
        check.valid &= !self
            .fields
            .iter()
            .any(|(_, v)| self.cleared.contains(&v.entity_id()) && ui::input_is_empty(v, cx));
        check
    }
    pub fn take(&mut self, name: String, w: &mut Window, cx: &mut App) -> SecretDraftInput {
        self.cleared = self
            .fields
            .iter()
            .filter(|(_, v)| !ui::input_is_empty(v, cx))
            .map(|(_, v)| v.entity_id())
            .collect();
        SecretDraftInput {
            name,
            platform: self.platform,
            note: ui::input_value(&self.note, cx).to_string(),
            vars: self
                .fields
                .iter()
                .map(|(key, value)| SecretVar {
                    name: ui::input_value(key, cx).to_string(),
                    value: std::mem::take(&mut *crate::lock::take(value, w, cx)),
                })
                .collect(),
        }
    }
    pub fn form(&self, name: &Entity<InputState>, preview: bool, theme: &Theme, cx: &Context<Sheet>) -> Div {
        let m = &theme.metrics;
        let mut form = div().flex().flex_col().gap(px(m.spacing[3]));
        if let Some(path) = &self.path {
            form = form.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(div().font_family(theme.terminal_family.clone()).truncate().child(path.clone()))
                    .child(ui::warning_text("ai-secret-plaintext", t("ui-ai-secret-plaintext"), theme)),
            )
        }
        if preview {
            return form.child(
                ui::scroll("ai-preview", div().h(px(m.dock_min)), ui::ScrollAxis::Vertical).children(
                    self.fields
                        .iter()
                        .map(|(key, _)| line(theme).child(cell(ui::input_value(key, cx).to_string())).child("•••")),
                ),
            );
        }
        let check = self.check(name, cx);
        let mut title = ui::text_input(name, theme).label(t("ui-ai-secret-name")).mono(true);
        if !ui::input_value(name, cx).is_empty() && !check.valid_name {
            title = title.error(t("ui-ai-secret-name-hint"))
        }
        let platforms = ui::dropdown(
            t("ui-ai-secret-platform"),
            PLATFORMS.map(|p| ui::Choice::new(platform_label(p)).icon(secrets::glyph(p))).into(),
            self.platform as usize,
            theme,
            cx.listener(|s, i, _, cx| {
                if let Some(d) = &mut s.secret {
                    d.platform = PLATFORMS[*i];
                    cx.notify()
                }
            }),
        );
        let add = ui::button(t("ui-ai-secret-add-var"), ui::ButtonKind::Text, Compact)
            .icon(Glyph::Plus)
            .disabled(!check.can_add)
            .on_click(cx.listener(|s, _, w, cx| {
                if let Some(d) = &mut s.secret
                    && d.check(&s.name, cx).can_add
                {
                    let field = variable(
                        SecretVar {
                            name: String::new(),
                            value: String::new(),
                        },
                        w,
                        cx,
                    );
                    let key = field.0.clone();
                    d.fields.push(field);
                    w.on_next_frame(move |w, cx| {
                        use gpui_kit::Focusable as _;
                        key.focus_handle(cx).focus(w, cx)
                    });
                    cx.notify()
                }
            }))
            .build(theme);
        let fields = div()
            .debug_selector(|| "ai-vars".into())
            .max_h(px(m.dock_min))
            .children(self.fields.iter().enumerate().map(|(i, (key, value))| {
                let mut value_field = ui::text_input(value, theme).large_mask();
                if self.cleared.contains(&value.entity_id()) && ui::input_is_empty(value, cx) {
                    value_field = value_field.error(t("ui-ai-secret-value"))
                }
                let mut field = ui::text_input(key, theme).mono(true);
                if check.invalid.iter().any(|n| n == ui::input_value(key, cx).as_ref()) {
                    field = field.error(t("ui-ai-secret-var-hint"))
                }
                div()
                    .id(("ai-var", i))
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(div().flex_1().min_w_0().child(field.build()))
                    .child(div().flex_1().min_w_0().child(value_field.build()))
                    .child(
                        ui::icon_button(t("ui-remove"), Glyph::X, ui::IconButtonSize::Inline)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(d) = &mut s.secret {
                                    ui::fill_input(&d.fields.remove(i).1, "", w, cx);
                                    cx.notify()
                                }
                            }))
                            .build(theme),
                    )
            }));
        form.debug_selector(|| "ai-secret-edit".into())
            .child(
                div().flex().gap(px(m.spacing[2])).child(div().flex_1().min_w_0().child(title.build())).child(
                    div()
                        .w(px(m.sidebar_width))
                        .flex()
                        .flex_col()
                        .gap(px(m.spacing[1]))
                        .child(
                            div()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextSecondary))
                                .child(t("ui-ai-secret-platform")),
                        )
                        .child(platforms),
                ),
            )
            .child(ui::text_input(&self.note, theme).label(t("ui-ai-secret-note")).build())
            .child(div().flex().items_center().child(cell(t("ui-ai-secret-vars"))).child(add))
            .child(ui::scroll("ai-vars", fields, ui::ScrollAxis::Vertical))
            .child(
                div()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(t("ui-ai-secret-var-hint")),
            )
    }
}
