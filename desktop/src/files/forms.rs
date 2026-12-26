//! Mirrors FileFormSheet.swift. Only confirmed failures are eligible for another move.
use super::*;
struct Form {
    store: Entity<Store>,
    place: FilesPlace,
    revision: u64,
    rows: Vec<String>,
    action: FileAction,
    input: Entity<InputState>,
    original: Option<FileModes>,
    edited: Option<FileModes>,
    invalid: Option<String>,
    subject: String,
    busy: bool,
    error: Option<String>,
    life: ui::SheetLife,
}
pub(super) fn present(store: Entity<Store>, p: FilesPlace, revision: u64, rows: Vec<String>, a: FileAction, w: &mut Window, cx: &mut App) {
    let original = if a == FileAction::Permissions {
        match store.read(cx).core().files().modes(p.session.clone(), p.dir.clone(), p.visit, rows.clone()) {
            Ok(mode) => Some(mode),
            Err(e) => {
                store.read(cx).overview.clone().update(cx, |s, cx| s.run(async move { Err(e) }, cx));
                return;
            }
        }
    } else {
        None
    };
    let label = t(if original.is_some() { "ui-files-mode-octal" } else { "ui-files-move-to" });
    let input = ui::input_state(label.clone(), label, false, w, cx);
    if let Some(mode) = original {
        ui::fill_input(&input, file_mode_octal(mode), w, cx);
        input.update(cx, |s, cx| s.set_selected_range(0..s.text().len(), cx))
    }
    let view = cx.new(|cx| {
        cx.subscribe(&input, |s: &mut Form, i, e: &InputEvent, cx| {
            if let Some(previous) = s.edited
                && matches!(e, InputEvent::Change)
                && !i.read(cx).is_composing()
            {
                let value = ui::input_value(&i, cx);
                if s.invalid.is_some() || file_mode_octal(previous) != value.as_ref() {
                    let edit = edit_file_mode(previous, value.to_string());
                    s.edited = Some(edit.modes);
                    s.invalid = edit.error;
                    s.error = None;
                    cx.notify()
                }
            }
        })
        .detach();
        Form {
            store,
            place: p,
            revision,
            subject: file_subject(rows.clone()),
            rows,
            invalid: None,
            action: a,
            input,
            original,
            edited: original,
            busy: false,
            error: None,
            life: Default::default(),
        }
    });
    crate::sheet::present(view.into(), w, cx);
}
impl Form {
    fn reply(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.life.closing() {
            return;
        }
        if !yes {
            self.life.close(cx);
            return;
        }
        let (p, revision) = (self.place.clone(), self.revision);
        let rows = self.rows.clone();
        let model = self.store.read(cx).core().files();
        let value = ui::input_value(&self.input, cx).to_string();
        let change = self.original.zip(self.edited).map(|(a, b)| file_mode_change(a, b));
        if rows.is_empty() || self.invalid.is_some() {
            return;
        }
        let action = self.action;
        self.busy = true;
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let result = if action == FileAction::Delete {
                model.delete(p.session, p.dir, p.visit, revision, rows).await.map(|_| vec![])
            } else if let Some(c) = change {
                model.set_mode(p, revision, rows, c.mask, c.bits).await.map(|_| vec![])
            } else {
                model.move_entries(p.session, p.dir, p.visit, revision, rows, value).await
            };
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(failures) if failures.is_empty() => {
                        s.life.close(cx);
                    }
                    Ok(failures) => {
                        let report = move_report(failures);
                        s.error = Some(report.error);
                        if let Some(subject) = report.subject {
                            s.subject = subject;
                        }
                        s.rows = report.retry;
                    }
                    Err(e) => s.error = Some(e.to_string()),
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn grid(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let modes = self.edited.unwrap();
        let column = || div().flex().flex_col().items_start().gap(px(m.spacing[2]));
        let labels = ["ui-files-mode-owner", "ui-files-mode-group", "ui-files-mode-others"]
            .map(|key| div().flex().items_center().h(px(m.h24)).text_color(theme.color(TextSecondary)).child(t(key)));
        let mut grid = div()
            .flex()
            .gap(px(m.spacing[3]))
            .debug_selector(|| "files-mode-sheet".into())
            .child(column().children(labels));
        for (j, kind) in ["ui-files-mode-read", "ui-files-mode-write", "ui-files-mode-execute"].into_iter().enumerate() {
            let mut checks = column();
            let label = gpui_kit::SharedString::from(t(kind));
            for i in 0..3 {
                let bit = 1 << (8 - i * 3 - j);
                let state = file_mode_state(modes, bit);
                let owner = cx.entity();
                checks = checks.child(div().id(("perm", i * 3 + j)).child(
                    ui::labeled_checkbox(label.clone(), state == Some(true), state.is_none(), ui::ButtonState::Normal, theme).on_change(move |on, _, w, cx| {
                        owner.update(cx, |s, cx| {
                            let mode = file_mode_bit(modes, bit, on == base::CheckboxState::Checked);
                            s.edited = Some(mode);
                            s.invalid = None;
                            s.error = None;
                            ui::fill_input(&s.input, file_mode_octal(mode), w, cx);
                            cx.notify()
                        })
                    }),
                ));
            }
            grid = grid.child(checks)
        }
        grid
    }
}
impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.original.is_some();
        let theme = self.store.read(cx).theme();
        let reply = cx.listener(|s, v: &bool, w, cx| s.reply(*v, w, cx));
        if self.action == FileAction::Delete {
            return ui::confirm_dialog(t("ui-files-delete-confirm"), t("ui-files-delete-note"), t("ui-delete"), true)
                .detail(
                    div()
                        .child(self.subject.clone())
                        .children(self.error.clone().map(|e| ui::error_text("files-form-error", e, theme))),
                )
                .life(self.life)
                .build(theme, reply)
                .into_any_element();
        }
        let bad = self.invalid.is_some();
        let m = &theme.metrics;
        let fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[3]))
            .when(mode, |d| d.child(self.grid(theme, cx)))
            .child(
                div().when(mode, |d| d.w(px(m.sheet_width / 5.))).child(
                    ui::text_input(&self.input, theme)
                        .mono(true)
                        .label(t(if mode { "ui-files-mode-octal" } else { "ui-files-move-to" }))
                        .build(),
                ),
            )
            .when_some(self.invalid.clone(), |d, error| d.child(ui::error_text_small("mode-invalid", error, theme)))
            .when_some(self.error.clone(), |d, e| d.child(ui::error_text_small("files-form-error", e, theme)));
        let actions = ui::actions_row(theme)
            .child(
                ui::button(t("ui-cancel"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(false, w, cx)))
                    .build(theme),
            )
            .child(
                ui::button(
                    t(if mode { "ui-files-mode-apply" } else { "ui-files-move-action" }),
                    ui::ButtonKind::Primary,
                    ui::ControlSize::Regular,
                )
                .id("files-apply")
                .disabled(self.busy || bad || self.rows.is_empty())
                .on_click(cx.listener(|s, _, w, cx| s.reply(true, w, cx)))
                .build(theme),
            );
        if mode {
            let title = t("ui-files-mode-title");
            let width = m.sheet_width * if rokan_app::i18n::current_language() == "ru" { 0.625 } else { 0.5 };
            let popup = ui::floating(theme)
                .bg(theme.color(crate::theme::ThemeColorName::Panel))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .p(px(m.spacing[4]))
                        .gap(px(m.spacing[3]))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(m.spacing[1]))
                                .child(
                                    div()
                                        .text_size(px(m.dialog_title))
                                        .text_color(theme.color(TextEmphasis))
                                        .font_weight(ui::SEMIBOLD)
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(m.body))
                                        .text_color(theme.color(TextSecondary))
                                        .child(self.subject.clone()),
                                ),
                        )
                        .child(fields),
                )
                .child(
                    div()
                        .border_t(px(m.separator))
                        .border_color(theme.color(Separator))
                        .px(px(m.spacing[4]))
                        .py(px(m.spacing[2]))
                        .child(actions),
                );
            return ui::form_popup(title.into(), popup, std::rc::Rc::new(reply), theme)
                .width(width)
                .dimmed()
                .life(self.life)
                .into_any_element();
        }
        ui::form_dialog(t("ui-files-move"), Some(self.subject.clone().into()), fields, actions, theme, reply)
            .dimmed()
            .life(self.life)
            .into_any_element()
    }
}
