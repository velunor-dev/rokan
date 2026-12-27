//! Mirrors RokanViews/Editor/EditorSheet.swift. Only the active body scrolls.
//! The footer remains available while a connection test runs.
//! The simple form has no room in it for the way to add a Windows computer beside the buttons, so that stands above them,
//! its icon in line with them.
//! The exit hook captures what to open next, as removing this sheet from the stack may drop the last handle to it.
use super::*;
use simple::Form;

impl Sheet {
    fn mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.busy() || self.advanced == on {
            return;
        }
        self.advanced = on;
        cx.notify();
        let settings = self.core.settings();
        cx.spawn(async move |weak, cx| {
            if let Err(e) = settings.set_editor_advanced(on).await {
                let _ = weak.update(cx, |s, cx| {
                    s.error = Some(e.to_string());
                    cx.notify()
                });
            }
        })
        .detach()
    }
    fn test(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.removing {
            return;
        }
        if self.editor.state().test == TestView::Running {
            self.editor.cancel_test()
        } else if self.flush(w, cx) {
            self.reveal(&self.editor.test())
        }
    }
    pub(super) fn question(&self) -> Option<(String, String, String)> {
        Some(match self.question.as_ref()? {
            Question::Discard(_) => (t("ui-discard-confirm"), String::new(), t("ui-discard")),
            Question::Clear(text) => (t("ui-editor-clear-confirm"), text.clone(), t("ui-save")),
            Question::Remove(key, _) => (t("ui-hostkey-remove-confirm"), key.clone(), t("ui-remove")),
            Question::Revoke(p) => (p.title.clone(), p.message.clone(), p.action.clone()),
        })
    }
}
impl Form<'_, '_> {
    fn footer(&self) -> Div {
        let theme = self.theme;
        let m = &theme.metrics;
        let cx = self.cx;
        let busy = self.sheet.busy();
        let disabled = busy || self.sheet.removing;
        let running = self.row.test == TestView::Running;
        let result = match &self.row.test {
            TestView::Passed { summary, text } => Some((format!("{} · {summary}", t("ui-editor-test-ok")), StatusOk, text.clone())),
            TestView::Failed { text } => Some((text.clone(), StatusAlert, text.clone())),
            _ => None,
        };
        let entry = self.row.id.is_none().then(|| {
            ui::button(t("win-setup-entry"), ui::ButtonKind::Text, Regular)
                .icon(Glyph::Monitor)
                .id("win-setup-entry")
                .disabled(disabled)
                .on_click(cx.listener(|s, _, w, cx| {
                    let group = s.editor.state().group;
                    s.cancel(Some(Next::Windows(group)), w, cx)
                }))
                .build(theme)
        });
        let (beside, above) = if self.sheet.advanced { (entry, None) } else { (None, entry) };
        let buttons = self
            .line()
            .items_center()
            .children(beside)
            .child(
                ui::button(t(if running { "ui-cancel" } else { "ui-editor-test" }), Secondary, Regular)
                    .icon(if running { Glyph::X } else { Glyph::Check })
                    .id("editor-test")
                    .disabled(disabled)
                    .on_click(cx.listener(|s, _, w, cx| s.test(w, cx)))
                    .build(theme),
            )
            .child(div().flex_1().min_w_0().when_some(result, |d, (text, color, tip)| {
                d.child(ui::tooltip(
                    "editor-test-result",
                    tip,
                    div().id("test-outcome").text_color(theme.color(color)).truncate().child(text),
                    theme,
                ))
            }))
            .child(
                ui::button(t("ui-cancel"), Secondary, Regular)
                    .id("editor-cancel")
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, w, cx| s.cancel(None, w, cx)))
                    .build(theme),
            )
            .children([false, true].map(|connect| {
                ui::button(
                    t(if connect { "ui-save-connect" } else { "ui-save" }),
                    if connect { Primary } else { Secondary },
                    Regular,
                )
                .id(if connect { "editor-save-connect" } else { "editor-save" })
                .disabled(disabled)
                .on_click(cx.listener(move |s, _, w, cx| s.save(connect, w, cx)))
                .own_enter()
                .build(theme)
            }));
        div()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(m.spacing[1]))
            .flex_none()
            .min_h(px(m.editor_footer_height))
            .pl(px(m.spacing[4]))
            .pr(px(m.spacing[3]))
            .when(above.is_some(), |d| d.py(px(m.spacing[2])))
            .children(above.map(|entry| div().flex().ml(px(-Regular.padding(theme))).child(entry)))
            .child(buttons)
    }
}
impl Render for Sheet {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.editor.state();
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let f = Form {
            sheet: self,
            row: &snap,
            theme,
            cx,
        };
        let title = t(if snap.id.is_some() { "ui-editor-title-edit" } else { "ui-editor-title-new" });
        let height = (f32::from(ui::dialog_room(w, theme).height) - 2. * m.spacing[4]).min(m.editor_advanced_height);
        let width = if self.advanced { m.editor_advanced_width } else { m.editor_simple_width };
        let head = ui::sheet_header(title.clone(), snap.id.as_ref().map(|_| snap.name.clone().into()), theme)
            .flex_none()
            .pr(px(m.spacing[1] - m.separator))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[0]))
                    .child(ui::seg_control(
                        "editor-mode",
                        ["ui-editor-mode-simple", "ui-editor-mode-advanced"]
                            .map(|k| ui::Choice::new(t(k)).disabled(self.busy()))
                            .into(),
                        self.advanced as usize,
                        Regular,
                        theme,
                        cx.listener(|s, n: &usize, _, cx| s.mode(*n == 1, cx)),
                    ))
                    .child(
                        ui::icon_button(t("ui-close"), Glyph::X, ui::IconButtonSize::Inline)
                            .id("editor-close")
                            .look(ui::IconLook::Bare)
                            .disabled(self.busy())
                            .on_click(cx.listener(|s, _, w, cx| s.cancel(None, w, cx)))
                            .build(theme),
                    ),
            );
        let line = || div().flex_none().h(px(m.separator)).bg(theme.color(Separator));
        let mut content = f
            .column()
            .p(px(m.spacing[4]))
            .line_height(px(m.icon_small))
            .children(f.error(Field::Form))
            .children(self.error.as_ref().map(|e| ui::error_text("editor-sheet-error", e.clone(), theme)))
            .when(!snap.import_warnings.is_empty(), |d| {
                d.child(
                    f.column()
                        .p(px(m.spacing[2]))
                        .rounded(px(m.radius))
                        .bg(theme.color(StatusWarn).opacity(0.15))
                        .children(snap.import_warnings.clone()),
                )
            });
        let mut body = div().flex().min_h_0();
        if self.advanced {
            let rows = self.connection_rows(&snap);
            body = body
                .flex_1()
                .child(f.nav(rows.len()))
                .child(div().w(px(m.separator)).bg(theme.color(Separator)));
            content = content.child(f.section(rows))
        } else {
            content = content.child(f.simple())
        }
        let body = body.child(ui::scroll(
            ("editor-body", if self.advanced { self.section as usize } else { 8 }),
            div().flex_1().min_w_0().child(content),
            ui::ScrollAxis::Vertical,
        ));
        let popup = ui::floating(theme)
            .debug_selector(|| "sheet-editor".into())
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            .max_h(px(height))
            .when(self.advanced, |d| d.h(px(height)))
            .on_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| {
                let key = &e.keystroke;
                if key.key == "s" && key.modifiers.secondary(cx) {
                    cx.stop_propagation();
                    s.save(false, w, cx)
                }
            }))
            .child(head)
            .child(line())
            .child(body)
            .child(line())
            .child(f.footer())
            .when(self.pending.is_some(), |d| d.child(div().absolute().inset_0().occlude()));
        let reply = cx.listener(|s, yes: &bool, w, cx| {
            if !yes {
                s.cancel(None, w, cx)
            }
        });
        let dialog = ui::form_popup(title.into(), popup, std::rc::Rc::new(reply), theme)
            .dimmed()
            .covered(self.question.is_some() || self.exiting.is_some() || self.nested.is_some())
            .fit_window(gpui_kit::size(px(width), px(0.)))
            .width(width)
            .life(self.life)
            .after_exit({
                let (restart, store) = (self.restart.clone(), self.store.clone());
                move |_, w, cx| match &restart {
                    Some(Next::Editor(action)) => open(action, w, cx),
                    Some(Next::Windows(group)) => windows_setup::open(store.clone(), group.clone(), None, w, cx),
                    None => {}
                }
            });
        div()
            .child(dialog)
            .when_some(self.question().or_else(|| self.exiting.clone()), |d, (title, text, action)| {
                d.child(
                    ui::confirm_dialog(title, text, action, true)
                        .layered()
                        .life(ui::SheetLife::exiting(self.question.is_none()))
                        .on_exit(cx.listener(|s, _, _, _| s.exiting = None))
                        .build(theme, cx.listener(|s, yes: &bool, w, cx| s.answer(*yes, w, cx))),
                )
            })
            .children(self.nested.clone())
    }
}
