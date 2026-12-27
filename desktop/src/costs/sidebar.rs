//! The filter of the page: its text and the scopes, which the core groups under headings.
use super::*;
use base::input::InputState;

pub(super) struct Filter {
    pub store: Entity<Store>,
    pub input: Option<Entity<InputState>>,
}

impl Filter {
    fn field(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = &self.input {
            return input.clone();
        }
        let feature = self.store.read(cx).features.costs.clone();
        let label = t("ui-costs-filter");
        let input = ui::input_state(label.clone(), label, false, w, cx);
        ui::fill_input(&input, feature.read(cx).snapshot.filter.clone(), w, cx);
        let model = feature.read(cx).model.clone();
        let mut last = ui::input_value(&input, cx);
        cx.observe(&input, move |_, input, cx| {
            let typed = ui::input_value(&input, cx);
            if !input.read(cx).is_composing() && typed != last {
                last = typed;
                model.set_filter(last.to_string())
            }
        })
        .detach();
        cx.observe_in(&feature, w, |s, feature, w, cx| {
            let filter = &feature.read(cx).snapshot.filter;
            if let Some(input) = &s.input
                && !input.read(cx).is_composing()
                && ui::input_value(input, cx).as_ref() != filter
            {
                let filter = filter.clone();
                ui::fill_input(input, filter, w, cx)
            }
            cx.notify()
        })
        .detach();
        self.input = Some(input.clone());
        input
    }
}

impl Render for Filter {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.field(w, cx);
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.costs.read(cx);
        let mut list = ui::scroll("cost-scopes", div().flex_1(), ui::ScrollAxis::Vertical).edge_fade(Background, theme);
        for (i, row) in f.snapshot.scopes.iter().enumerate() {
            if let Some(heading) = &row.heading {
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .pl(px(m.spacing[2]))
                        .h(px(m.h40))
                        .map(ui::heading(theme))
                        .child(heading.clone()),
                )
            }
            let glyph = match row.scope {
                CostScope::All => Some(Glyph::ListBullets),
                CostScope::Hosts => Some(kind_icon(CostKind::Host)),
                CostScope::Domains => Some(kind_icon(CostKind::Domain)),
                _ => None,
            };
            let (id, title, count) = (("cost-scope", i), row.title.clone(), Some(row.count.to_string().into()));
            let selected = row.scope == f.snapshot.scope;
            let line = match glyph {
                Some(glyph) => ui::sidebar_row(id, title, icon(glyph, px(m.icon_small), theme.color(Icon)), count, selected, theme),
                None => ui::sidebar_text_row(id, title, count, selected, theme),
            };
            let (model, scope) = (f.model.clone(), row.scope.clone());
            list = list.child(line.on_click(move |_, _, _| model.show(scope.clone())))
        }
        ui::sidebar(ui::sidebar_filter(&input, theme).build(), theme).child(list)
    }
}
