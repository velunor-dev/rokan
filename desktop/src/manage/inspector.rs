//! Mirrors ManageInspector in ManagePage.swift.
use super::*;
pub(crate) fn panel(root: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|_| Inspector(root)).into()
}
struct Inspector(Entity<Store>);
impl Render for Inspector {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use ManageSection::*;
        let store = self.0.read(cx).features.manage.clone();
        let current = store.read(cx).section();
        let motion = self.0.read(cx).theme().motion;
        let shown = ui::motion::swap("manage-section", current, motion, w, cx);
        let (header, section): SectionViews<Option<common::InspectorHeader>, Option<AnyElement>> = match current {
            Services => (services::State::inspector_header, services::inspector),
            Cron => (cron::State::inspector_header, cron::inspector),
            Logs => (logs::State::inspector_header, logs::inspector),
            Firewall => (firewall::State::inspector_header, firewall::inspector),
            Security => (security::State::inspector_header, security::inspector),
            Sites => (sites::State::inspector_header, sites::inspector),
            Certs => (certs::State::inspector_header, certs::inspector),
            Plugins => return div(),
        };
        let selected = header(&self.0, w, cx);
        let theme = self.0.read(cx).theme();
        let m = &theme.metrics;
        let header = ui::panel_header(theme)
            .debug_selector(|| "manage-inspector-header".into())
            .h(px(m.h44))
            .text_size(px(m.body))
            .text_color(theme.color(Text));
        let title = div().debug_selector(|| "manage-inspector-title".into()).flex_1().min_w_0().overflow_hidden();
        let header = if let Some(selected) = selected {
            header
                .child(
                    title
                        .text_size(px(m.title))
                        .font_weight(ui::SEMIBOLD)
                        .text_color(theme.color(TextEmphasis))
                        .child(selected.title),
                )
                .children(selected.actions)
        } else {
            header.child(title.font_weight(gpui_kit::FontWeight::NORMAL).child(sidebar::title(current)))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .opacity(shown)
            .child(header.child(div().flex_none().w(px(m.h32))))
            .when(store.read(cx).inspector_error(), |e| {
                e.children(common::ManageErrorBar::view(&store, theme, cx))
            })
            .child(div().flex_1().min_h_0().children(section(&store, w, cx)))
    }
}
