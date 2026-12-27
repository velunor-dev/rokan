//! The details of the selected cost. Another cost starts at the top, and the last one stays while the panel closes.
use super::*;

struct Detail {
    store: Entity<Store>,
    last: Option<CostDetail>,
    scroll: gpui_kit::ScrollHandle,
}

pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.costs.clone(), |_: &mut Detail, _, cx| cx.notify()).detach();
        Detail {
            store,
            last: None,
            scroll: gpui_kit::ScrollHandle::new(),
        }
    })
    .into()
}

impl Detail {
    fn header(&self, detail: &CostDetail, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m.h44))
            .pl(px(m.spacing[2]))
            .pr(px(m.h32))
            .gap(px(m.spacing[1]))
            .child(icon(kind_icon(detail.kind), px(m.icon), theme.color(Icon)).flex_none())
            .child(
                ui::clipped("cost-detail-name", detail.name.clone(), theme)
                    .flex_1()
                    .min_w_0()
                    .text_size(px(m.title))
                    .font_weight(ui::SEMIBOLD)
                    .text_color(theme.color(TextEmphasis)),
            )
            .child(actions::more("cost-detail-more", &self.store, &detail.id, &detail.actions, cx))
    }

    fn buttons(&self, detail: &CostDetail, cx: &Context<Self>) -> Div {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let button = |id: &'static str, label, glyph, run: fn(&Entity<Store>, &str, &mut Window, &mut App)| {
            let (store, cost) = (self.store.clone(), detail.id.clone());
            ui::button(t(label), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                .id(id)
                .icon(glyph)
                .on_click(move |_, w, cx| run(&store, &cost, w, cx))
                .build(theme)
        };
        let actions = detail.actions.iter().map(|action| match action {
            CostAction::Renew => button("cost-detail-renew", "ui-costs-renewed", Glyph::Check, |store, id, w, cx| {
                actions::act(store, id, CostAction::Renew, w, cx)
            }),
            CostAction::LookUp => button("cost-detail-look-up", "ui-costs-look-up", Glyph::ArrowClockwise, |store, id, w, cx| {
                actions::act(store, id, CostAction::LookUp, w, cx)
            }),
        });
        div()
            .flex()
            .flex_wrap()
            .gap(px(m.spacing[1]))
            .p(px(m.spacing[2]))
            .children(actions)
            .child(button("cost-detail-edit", "ui-host-action-edit", Glyph::PencilSimple, actions::edit))
    }

    fn hosts(&self, detail: &CostDetail, cx: &Context<Self>) -> ui::DetailSection {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let row = |host: &CostHost| {
            let status = if host.connected { ui::Status::Ok } else { ui::Status::Offline };
            div()
                .id(SharedString::from(format!("cost-host-{}", host.connection)))
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .h(px(m.h28))
                .child(ui::status_dot("status", status, theme))
                .child(ui::clipped("name", host.name.clone(), theme).flex_1().min_w_0())
                .child(
                    div()
                        .flex_none()
                        .font_features(ui::numeric())
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextTertiary))
                        .child(host.address.clone()),
                )
        };
        let body = match detail.hosts.is_empty() {
            true => note(t("ui-costs-no-hosts"), theme).text_color(theme.color(TextTertiary)),
            false => div().children(detail.hosts.iter().map(row)),
        };
        let (store, id) = (self.store.clone(), detail.id.clone());
        let link = actions::icon_button("cost-detail-hosts", "ui-key-related", Glyph::Plus, theme)
            .on_click(move |_, w, cx| actions::edit(&store, &id, w, cx))
            .build(theme);
        let count = Some(detail.hosts.len().to_string());
        ui::detail_section(&self.store, "cost-hosts", t("ui-key-related"), count, body).with_action(div().pr(px(m.spacing[0])).child(link))
    }

    fn facts(&self, id: &'static str, title: &str, facts: &[CostFact], cx: &Context<Self>) -> ui::DetailSection {
        let theme = self.store.read(cx).theme();
        let lines = facts.iter().enumerate().map(|(i, line)| fact(format!("{id}-{i}"), line, theme));
        ui::detail_section(&self.store, id, t(title), None, div().children(lines))
    }
}

fn note(text: String, theme: &Theme) -> Div {
    div().py(px(theme.metrics.spacing[0])).whitespace_normal().child(text)
}

fn banner<'a>(banner: &CostBanner, theme: &'a Theme) -> ui::PanelBanner<'a> {
    let shown = ui::panel_banner(banner.title.clone(), theme);
    let shown = match banner.tone {
        CostTone::Alert => shown.warning(),
        CostTone::Warning => shown.caution(),
        CostTone::Plain | CostTone::Muted => shown.symbol(Glyph::Warning),
    };
    match &banner.text {
        Some(text) => shown.detail(text.clone()),
        None => shown,
    }
}

impl Render for Detail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let now = s.features.costs.read(cx).snapshot.detail.as_ref();
        if now.is_some_and(|now| self.last.as_ref().is_none_or(|last| last.id != now.id)) {
            self.scroll.set_offset(Default::default())
        }
        crate::dock::keep(&mut self.last, now);
        let Some(detail) = &self.last else { return div() };
        let notes = match detail.notes.is_empty() {
            true => note(t("ui-costs-no-notes"), theme).text_color(theme.color(TextTertiary)),
            false => note(detail.notes.clone(), theme).text_color(theme.color(TextSecondary)),
        };
        let body = ui::scroll("cost-detail", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical)
            .handle(&self.scroll)
            .edge_fade(Panel, theme)
            .bg(theme.color(Panel))
            .child(self.buttons(detail, cx))
            .children(detail.banner.as_ref().map(|shown| banner(shown, theme)))
            .child(self.facts("cost-renewal", "costs-column-renewal", &detail.renewal, cx))
            .when(!detail.registry.is_empty(), |e| {
                e.child(self.facts("cost-registry", "ui-costs-registry", &detail.registry, cx))
            })
            .when(detail.kind == CostKind::Host, |e| e.child(self.hosts(detail, cx)))
            .child(ui::detail_section(&self.store, "cost-notes", t("ui-editor-notes"), None, notes));
        div()
            .flex()
            .flex_col()
            .size_full()
            .debug_selector(|| "cost-detail".into())
            .text_size(px(m.body))
            .child(self.header(detail, cx))
            .child(body)
    }
}
