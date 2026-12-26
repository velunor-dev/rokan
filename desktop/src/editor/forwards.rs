//! Mirrors RokanViews/Editor/EditorForwards.swift. Forward edits have an
//! independent save lifecycle and leave the connection draft mounted.
use super::*;
use rokan_app::forwards::{ForwardOrigin, ForwardRow};
impl Sheet {
    pub(super) fn connection_rows(&self, row: &EditorSnapshot) -> Vec<ForwardRow> {
        row.id.as_ref().map_or_else(Vec::new, |id| self.core.forwards().rows_for(id.clone()))
    }
    fn forward(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let model = self.core.forwards();
        if let Some(id) = id {
            model.begin_edit(id, ForwardOrigin::Editor)
        } else {
            model.begin_new(ForwardOrigin::Editor, self.editor.state().id)
        }
        if let Some(view) = crate::forwards::sheet::build(self.store.clone(), true, w, cx) {
            cx.subscribe(&view, |s, _, _: &crate::forwards::sheet::Closed, cx| {
                s.nested = None;
                cx.notify()
            })
            .detach();
            self.nested = Some(view.into());
            cx.notify()
        }
    }
    fn auto_start(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        if self.saving_forward || self.busy() {
            return;
        }
        self.saving_forward = true;
        cx.notify();
        let model = self.core.forwards();
        cx.spawn(async move |weak, cx| {
            let result = model.set_auto_start(id, on).await;
            let _ = weak.update(cx, |s, cx| {
                s.saving_forward = false;
                s.error = result.err().map(|e| e.to_string());
                cx.notify()
            });
        })
        .detach()
    }
}
impl simple::Form<'_, '_> {
    pub(super) fn forwards(&self, rows: Vec<ForwardRow>) -> Div {
        let theme = self.theme;
        let body = self.column().child(div().font_weight(ui::SEMIBOLD).child(t("ui-editor-section-forwards")));
        if self.row.id.is_none() {
            return body.child(self.note("ui-editor-forwards-after-save"));
        }
        body.child(self.note("ui-editor-forwards-note"))
            .when(rows.is_empty(), |d| d.child(self.note("ui-editor-forwards-none")))
            .when(!rows.is_empty(), |d| d.child(self.note("ui-forward-auto-start").text_right()))
            .children(rows.into_iter().enumerate().map(|(i, row)| {
                let owner = self.cx.entity().downgrade();
                let id = row.id.clone();
                let name = row.title;
                let label = format!("{} · {}", t("ui-forward-auto-start"), name);
                self.line()
                    .items_center()
                    .id(("editor-forward", i))
                    .child(div().flex_1().truncate().child(name))
                    .child(row.target)
                    .child(
                        div().id(("editor-forward-auto", i)).child(
                            ui::toggle(
                                label,
                                row.auto_start,
                                if self.sheet.saving_forward {
                                    ButtonState::Disabled
                                } else {
                                    ButtonState::Normal
                                },
                                theme,
                            )
                            .on_change(move |on, _, _, cx| {
                                let _ = owner.update(cx, |s, cx| s.auto_start(id.clone(), on, cx));
                            }),
                        ),
                    )
                    .child(
                        ui::icon_button(t("ui-host-action-edit"), Glyph::PencilSimple, ui::IconButtonSize::Toolbar)
                            .id(("editor-forward-edit", i))
                            .look(ui::IconLook::Bare)
                            .on_click(self.cx.listener(move |s, _, w, cx| s.forward(Some(row.id.clone()), w, cx)))
                            .build(theme),
                    )
            }))
            .child(
                div().flex().child(
                    ui::button(t("ui-editor-forwards-add"), Secondary, Regular)
                        .icon(Glyph::Plus)
                        .id("editor-forward-add")
                        .on_click(self.cx.listener(|s, _, w, cx| s.forward(None, w, cx)))
                        .build(theme),
                ),
            )
    }
}
