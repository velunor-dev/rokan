//! Mirrors ConflictModel in ConflictView.swift. Capture the front ID so a stale click cannot answer the next conflict.
use super::*;
impl TransfersStore {
    pub(super) fn answer(&mut self, id: &str, choice: Option<ConflictChoice>, cx: &mut Context<Self>) {
        if self.header.pending.as_ref().map(|p| p.id.as_str()) != Some(id) {
            return;
        }
        let rest = self.rest.take();
        if let Some(choice) = choice {
            self.error.set(self.model.resolve(id.into(), choice, rest.as_deref() == Some(id)));
        } else {
            self.model.defer_conflict(id.into())
        }
        cx.notify()
    }
}
pub fn conflict(s: &Store, w: &mut Window, cx: &App) -> Option<AnyElement> {
    if !w.visibility().is_visible() {
        return None;
    }
    let owner = &s.features.transfers;
    let open = owner.read(cx).header.pending.is_some();
    Some(Conflict { owner: owner.clone(), open }.into_any_element())
}
#[derive(IntoElement)]
struct Conflict {
    owner: Entity<TransfersStore>,
    open: bool,
}
impl RenderOnce for Conflict {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(root) = crate::sheet::root(w, cx) else {
            return gpui_kit::Empty.into_any_element();
        };
        let store = root.read(cx).store.clone();
        let owner = &self.owner;
        let tr = owner.read(cx);
        let Some(p) = tr.header.pending.as_ref().or(tr.previous.as_ref()) else {
            return gpui_kit::Empty.into_any_element();
        };
        let s = store.read(cx);
        let row = tr.model.row(p.transfer.clone());
        let down = row.as_ref().is_some_and(|r| r.direction == TransferDirection::Download);
        let host = row.map(|r| format!("{} · {}", t(if down { "ui-transfers-download" } else { "ui-transfers-upload" }), r.host).into());
        let sep = if down { std::path::MAIN_SEPARATOR } else { '/' };
        let folder = p.target.rfind(sep).map_or(&*p.target, |end| &p.target[..=end]);
        let note = if p.changed {
            p.name.clone()
        } else {
            arg(
                if down {
                    "ui-transfers-conflict-download-note"
                } else {
                    "ui-transfers-conflict-upload-note"
                },
                "path",
                folder.into(),
            )
        };
        let title = if p.changed {
            t("ui-transfers-conflict-changed")
        } else {
            arg("ui-replace-title", "name", p.name.clone())
        };
        let theme = s.theme();
        let m = &theme.metrics;
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .debug_selector(|| "sheet-transfers-conflict".into())
            .child(note)
            .child(div().truncate().child(p.target.clone()));
        for (key, value) in [
            ("ui-transfers-conflict-existing", &p.existing),
            (
                if down {
                    "ui-transfers-conflict-download"
                } else {
                    "ui-transfers-conflict-incoming"
                },
                &p.incoming,
            ),
        ] {
            if !value.is_empty() {
                fields = fields.child(ui::key_value_line(key, t(key), value.clone(), false, theme))
            }
        }
        if tr.header.conflict_count > 1 {
            fields = fields.child(label_count("ui-transfers-conflict-more".into(), tr.header.conflict_count - 1))
        }
        if offer_rest(p.others, p.changed) {
            let id = p.id.clone();
            let f = owner.clone();
            fields = fields.child(
                ui::labeled_checkbox(
                    t("ui-transfers-conflict-rest"),
                    tr.rest.as_ref() == Some(&id),
                    false,
                    ui::ButtonState::Normal,
                    theme,
                )
                .on_change(move |on, _, _, cx| {
                    f.update(cx, |s, cx| {
                        if s.header.pending.as_ref().is_some_and(|p| p.id == id) {
                            s.rest = (on == base::CheckboxState::Checked).then(|| id.clone());
                            cx.notify()
                        }
                    })
                }),
            )
        }
        let mut buttons = div().flex().gap(px(m.spacing[1]));
        for (id, key, choice) in [
            ("transfer-skip", "ui-transfers-conflict-skip", Some(ConflictChoice::Skip)),
            ("transfer-cancel", "ui-cancel", None),
            ("transfer-overwrite", "ui-transfers-conflict-overwrite", Some(ConflictChoice::Overwrite)),
        ] {
            let f = owner.clone();
            let conflict = p.id.clone();
            buttons = buttons.child(
                ui::button(
                    t(key),
                    if choice == Some(ConflictChoice::Overwrite) {
                        ui::ButtonKind::Danger
                    } else {
                        ui::ButtonKind::Secondary
                    },
                    ui::ControlSize::Regular,
                )
                .id(id)
                .on_click(move |_, _, cx| f.update(cx, |s, cx| s.answer(&conflict, choice, cx)))
                .build(theme),
            )
        }
        let f = owner.clone();
        let id = p.id.clone();
        let exited = owner.clone();
        ui::form_dialog(title, host, fields, buttons, theme, move |_, _, cx| {
            f.update(cx, |s, cx| s.answer(&id, None, cx))
        })
        .above(0)
        .life(ui::SheetLife::exiting(!self.open))
        .on_exit(move |_, _, cx| exited.update(cx, |s, _| s.previous = None))
        .into_any_element()
    }
}
