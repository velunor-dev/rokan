//! Mirrors RokanViews/Forwards/ForwardsSidebar.swift. Host and kind filters compose.
use super::*;
use base::input::InputState;

pub(super) struct Filter {
    pub store: Entity<Store>,
    pub input: Option<Entity<InputState>>,
}

impl Render for Filter {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let feature = self.store.read(cx).features.forwards.clone();
        let input = self.input.get_or_insert_with(|| {
            let field = ui::input_state(t("ui-forwards-filter"), t("ui-forwards-filter"), false, w, cx);
            let model = feature.read(cx).model.clone();
            let mut last = feature.read(cx).snapshot.filter.query.clone();
            if !last.is_empty() {
                ui::fill_input(&field, last.clone(), w, cx)
            }
            cx.observe(&field, move |_, field, cx| {
                if !field.read(cx).is_composing() && ui::input_value(&field, cx).as_ref() != last {
                    last = ui::input_value(&field, cx).to_string();
                    let mut filter = model.state().filter;
                    if filter.query != last {
                        filter.query = last.clone();
                        model.set_filter(filter)
                    }
                }
            })
            .detach();
            cx.observe_in(&feature, w, |s, feature, w, cx| {
                let query = &feature.read(cx).snapshot.filter.query;
                if let Some(input) = &s.input
                    && !input.read(cx).is_composing()
                    && ui::input_value(input, cx).as_ref() != query
                {
                    let query = query.clone();
                    ui::fill_input(input, query, w, cx)
                }
                cx.notify()
            })
            .detach();
            field
        });
        let snap = &feature.read(cx).snapshot;
        let kind = snap.filter.kind.map(|k| k as usize + 1).unwrap_or(0);
        let host = snap.hosts.iter().position(|h| Some(&h.connection) == snap.filter.connection.as_ref());
        let f = feature.read(cx);
        let snap = &f.snapshot;
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let heading = |key| {
            div()
                .flex()
                .items_center()
                .pl(px(m.spacing[2]))
                .h(px(m.h40))
                .map(ui::heading(theme))
                .child(t(key))
        };
        let row = |n: usize, label: String, lead: AnyElement, count: u32, active: bool| {
            let model = f.model.clone();
            let id = n.checked_sub(4).map(|index| snap.hosts[index].connection.clone());
            ui::sidebar_row(("forward-filter", n), label, lead, Some(count.to_string().into()), active, theme).on_click(move |_, _, _| {
                let mut filter = model.state().filter;
                if n == 0 {
                    filter.kind = None;
                    filter.connection = None
                } else if let Some(id) = &id {
                    filter.connection = (filter.connection.as_ref() != Some(id)).then(|| id.clone())
                } else {
                    let k = KINDS[n - 1];
                    filter.kind = (filter.kind != Some(k)).then_some(k)
                }
                model.set_filter(filter)
            })
        };
        let mut list = ui::scroll("forward-filters", div().flex_1(), ui::ScrollAxis::Vertical)
            .edge_fade(Background, theme)
            .child(row(
                0,
                t("ui-forwards-all"),
                icon(Glyph::TextAlignLeft, px(m.icon_small), theme.color(Icon)).into_any_element(),
                snap.total,
                kind == 0 && host.is_none(),
            ))
            .child(heading("ui-forwards-sidebar-kinds"));
        for (n, k) in KINDS.into_iter().enumerate() {
            let (flag, name, help) = kind_info(k);
            let item = row(
                n + 1,
                t(name),
                div().flex_none().whitespace_nowrap().text_size(px(m.caption)).child(flag).into_any_element(),
                [snap.local, snap.remote, snap.dynamic][n],
                kind == n + 1,
            );
            list = list.child(ui::tooltip(("kind-help", n), t(help), item, theme))
        }
        if !snap.hosts.is_empty() {
            list = list.child(heading("ui-forwards-sidebar-hosts"));
            for (n, h) in snap.hosts.iter().enumerate() {
                let dot = ui::status_dot("status", if h.running { ui::Status::Ok } else { ui::Status::Offline }, theme).size(px(m.spacing[2]));
                list = list.child(row(n + 4, h.name.clone(), dot.into_any_element(), h.count, host == Some(n)))
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(m.spacing[1]))
            .gap(px(m.spacing[2]))
            .child(div().mr(px(m.h32)).child(ui::text_input(input, theme).build()))
            .child(list)
    }
}
