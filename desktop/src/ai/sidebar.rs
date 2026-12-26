//! Mirrors RokanViews/Ai/AiPage.swift (AiSidebar).
use super::*;
struct Sidebar(Entity<Store>);
pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        observe(&store, cx);
        Sidebar(store)
    })
    .into()
}
impl Render for Sidebar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = w
            .use_keyed_state("ai-sections-focus", cx, |_, cx| ui::list_nav::ListFocus::new(cx))
            .read(cx)
            .clone();
        let s = self.0.read(cx);
        let active = s.features.ai.read(cx).state.section as usize;
        let ai = s.features.ai.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let items = [
            (AiSection::Keys, "ui-ai-keys", Glyph::Key, Some(ai.catalog.keys.len())),
            (AiSection::Secrets, "ui-ai-secrets", Glyph::Lock, Some(ai.catalog.secrets.len())),
            (AiSection::Calls, "ui-ai-calls", Glyph::ListBullets, None),
            (AiSection::Clients, "ui-ai-clients", Glyph::Link, None),
        ];
        let model = ai.model.clone();
        ui::list_nav::roving(column(theme).id("ai-sections"), &focus, true, ui::RowKind::Nav, t("ui-nav-ai"))
            .p(px(m.spacing[1]))
            .children(items.into_iter().enumerate().map(|(i, (section, label, glyph, count))| {
                let model = ai.model.clone();
                let row = ui::sidebar_row(
                    ("ai-section", i),
                    t(label),
                    icon(glyph, px(m.icon_small), theme.color(Icon)),
                    count.map(|v| v.to_string().into()),
                    active == i,
                    theme,
                );
                ui::list_nav::rove(row, active == i, &focus).on_click(move |_, _, _| model.select_section(section))
            }))
            .on_key_down(move |e, w, cx| {
                if let Some(i) = ui::arrows(Some(active), items.len()).focus(focus.row()).key(e, w, cx) {
                    model.select_section(items[i].0)
                }
            })
    }
}
