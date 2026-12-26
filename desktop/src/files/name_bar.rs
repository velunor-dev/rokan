//! Mirrors FileNameBar.swift. A delayed response can only complete the naming session that sent it, told by its field.
//! Its error is its own, as a refresh or sort that succeeds clears the page's. Every path that drops the bar goes
//! through `close_name`, so a request still running does not select the new name.
use super::*;
pub(super) struct Naming {
    input: Entity<InputState>,
    place: FilesPlace,
    row: Option<(u64, String)>,
    busy: bool,
    pub(super) error: Option<String>,
}
impl FilesStore {
    pub(super) fn close_name(&mut self) {
        if self.naming.take().is_some() {
            self.core.files().cancel_naming()
        }
    }
    pub(super) fn name(&mut self, place: FilesPlace, row: Option<(u64, String)>, w: &mut Window, cx: &mut Context<Self>) {
        self.close_name();
        let input = ui::input_state(t("ui-files-name"), t("ui-files-name"), false, w, cx);
        if let Some((_, id)) = &row {
            ui::fill_input(&input, id.clone(), w, cx)
        }
        input.focus_handle(cx).focus(w, cx);
        ui::on_enter(&input, w, cx, |s, _, _, w, cx| s.submit(w, cx));
        self.naming = Some(Naming {
            place,
            row,
            input,
            busy: false,
            error: None,
        });
        self.error.clear();
        cx.notify()
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.naming.as_mut() else { return };
        if n.busy {
            return;
        }
        n.busy = true;
        n.error = None;
        let input = n.input.clone();
        let name = ui::input_value(&input, cx).to_string();
        let p = n.place.clone();
        let row = n.row.clone();
        let model = self.core.files();
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let result = match row {
                Some((revision, id)) => model.rename(p.session, p.dir, p.visit, revision, id, name).await,
                None => model.make_folder(p.session, p.dir, p.visit, name).await,
            };
            let _ = weak.update_in(cx, |s, w, cx| {
                let Some(n) = s.naming.as_mut().filter(|n| n.input == input) else { return };
                match result {
                    Ok(()) => {
                        s.naming = None;
                        s.focus.focus(w, cx)
                    }
                    Err(e) => {
                        n.busy = false;
                        n.error = Some(e.to_string())
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
}
pub(super) fn bar(n: &Naming, f: &Entity<FilesStore>, t0: &Theme) -> Div {
    let submit = f.clone();
    let cancel = f.clone();
    div()
        .flex()
        .items_center()
        .gap(px(t0.metrics.spacing[1]))
        .debug_selector(|| "file-name-bar".into())
        .child(div().flex_1().child(ui::text_input(&n.input, t0).build()))
        .child(
            ui::button(
                t(if n.row.is_some() { "ui-files-action-rename" } else { "ui-files-new-folder" }),
                ui::ButtonKind::Primary,
                ui::ControlSize::Compact,
            )
            .disabled(n.busy)
            .on_click(move |_, w, cx| submit.update(cx, |s, cx| s.submit(w, cx)))
            .build(t0),
        )
        .child(
            ui::button(t("ui-cancel"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                .on_click(move |_, w, cx| {
                    cancel.update(cx, |s, cx| {
                        s.close_name();
                        s.focus.focus(w, cx);
                        cx.notify()
                    })
                })
                .build(t0),
        )
}
