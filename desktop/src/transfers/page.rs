//! Mirrors TransfersPage.swift.
use super::*;
pub fn page(store: Entity<Store>, cx: &mut App) -> gpui_kit::AnyView {
    let owner = store.read(cx).features.transfers.clone();
    let mut epoch = store.read(cx).lock_epoch;
    owner.update(cx, |_, cx| {
        cx.observe(&store, move |tr, store, cx| {
            let next = store.read(cx).lock_epoch;
            if next != epoch {
                epoch = next;
                tr.previous = None;
                tr.rest = None;
                tr.error.clear();
                cx.notify()
            }
        })
        .detach()
    });
    surface("page", store, cx)
}
impl Render for Surface {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.id == "transfers-filter" {
            return self.sidebar(w, cx).into_any_element();
        }
        let owner = self.store.read(cx).features.transfers.clone();
        if self.id == "transfer-detail" {
            let tr = owner.read(cx);
            let row = tr.header.selected.clone().and_then(|id| tr.model.row(id));
            let now = row.map(|row| (row, tr.header.clone()));
            crate::dock::keep(&mut self.last, now.as_ref());
            let Some((row, header)) = &self.last else { return div().into_any_element() };
            return detail::view(row, header, &owner, &self.store, cx);
        }
        let page = self.id == "page";
        let list = if page { TransferList::Page } else { TransferList::Panel };
        let h = &owner.read(cx).header;
        let groups = if page { &h.page.sections } else { &h.panel.sections };
        let expanded = groups.iter().map(|g| (g.group, !h.collapsed.contains(&g.group))).collect::<Vec<_>>();
        let motion = self.store.read(cx).theme().motion;
        let fade = expanded
            .into_iter()
            .map(|(group, open)| ui::motion::expansion(("transfer-section", group as usize), open, motion, w, cx))
            .collect();
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let tr = owner.read(cx);
        let h = &tr.header;
        let mut body = div().size_full().flex().flex_col().text_size(px(m.body)).text_color(theme.color(Text));
        if let Some(e) = tr.error.text() {
            body = body.child(ui::error_text("transfers-error", e.clone(), theme))
        }
        if page {
            body = body.child(toolbar::bar(&self.store, cx))
        } else if tr.error.text().is_none() {
            body = body.child(panel::summary(h, theme))
        }
        let head = if page { &h.page } else { &h.panel };
        if head.shown_count == 0 {
            body = body.child(
                div()
                    .p(px(m.spacing[2]))
                    .child(t(if h.total == 0 { "ui-transfers-empty" } else { "ui-transfers-no-match" })),
            )
        } else {
            body = body.child(table::list(&self.store, list, fade, w, cx))
        }
        body.into_any_element()
    }
}
