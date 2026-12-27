//! Mirrors ForwardDetailModel in RokanViews/Forwards/ForwardDetail.swift. Both
//! directions use the same scale and the same first non-missing sample.
use super::*;
use rokan_app::format::rate;

pub(super) struct Detail {
    #[cfg(test)]
    pub(super) draws: u64,
    store: Entity<Store>,
    traffic: Entity<Traffic>,
    pub(super) last: Option<(ForwardRow, ForwardDetails)>,
}

struct Traffic {
    store: Entity<Store>,
    received: Vec<Option<u64>>,
    sent: Vec<Option<u64>>,
}

fn selected(snap: &ForwardsSnapshot) -> Option<&ForwardRow> {
    snap.rows.iter().find(|r| Some(&r.id) == snap.selection.as_ref())
}

pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let feature = store.read(cx).features.forwards.clone();
        let traffic = cx.new(|cx| {
            cx.subscribe(&store, |_: &mut Traffic, _, _: &crate::bridge::SettingsChanged, cx| cx.notify())
                .detach();
            cx.observe(&feature, |chart: &mut Traffic, feature, cx| {
                if let Some(row) = selected(&feature.read(cx).snapshot)
                    && (chart.received != row.received_rates || chart.sent != row.sent_rates)
                {
                    chart.received.clone_from(&row.received_rates);
                    chart.sent.clone_from(&row.sent_rates);
                    cx.notify()
                }
            })
            .detach();
            let row = selected(&feature.read(cx).snapshot);
            Traffic {
                store: store.clone(),
                received: row.map(|r| r.received_rates.clone()).unwrap_or_default(),
                sent: row.map(|r| r.sent_rates.clone()).unwrap_or_default(),
            }
        });
        cx.observe(&feature, |_: &mut Detail, _, cx| cx.notify()).detach();
        Detail {
            #[cfg(test)]
            draws: 0,
            store,
            traffic,
            last: None,
        }
    })
    .into()
}

impl Render for Traffic {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let (top, chart) = ui::chart::recent(&self.received, &self.sent, theme);
        let mut legend = div()
            .flex()
            .justify_center()
            .font_family(theme.terminal_family.clone())
            .gap(px(9. * m.scale))
            .text_size(px(m.caption))
            .line_height(px(m.h20));
        for (rates, label, color) in [
            (&self.received, "ui-transfers-download", TextSecondary),
            (&self.sent, "ui-transfers-upload", StatusInfo),
        ] {
            let speed = rates.last().copied().flatten().map(rate).unwrap_or_default();
            let ink = theme.color(color);
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .text_color(ink)
                    .child(div().flex_none().w(px(m.spacing[2])).h(px(m.accent_line)).rounded_full().bg(ink))
                    .child(format!("{} {speed}", t(label))),
            )
        }
        let limit = rate(top);
        let scale = div()
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .items_end()
            .text_size(px(m.caption))
            .line_height(px(m.spacing[3]))
            .text_color(theme.color(TextTertiary))
            .child(limit.clone())
            .child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(m.chart_height * ui::chart::RECENT_ZERO - m.spacing[3] / 2.))
                    .child("0"),
            )
            .child(limit);
        div()
            .child(
                div()
                    .h(px(m.chart_height))
                    .flex()
                    .gap(px(m.spacing[1]))
                    .child(scale)
                    .child(div().flex_1().min_w_0().child(chart)),
            )
            .child(legend)
    }
}

impl Render for Detail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        let store = self.store.read(cx);
        let feature = &store.features.forwards;
        let f = feature.read(cx);
        let snap = &f.snapshot;
        let now = selected(snap).map(|row| (row.clone(), f.model.details(row.id.clone())));
        crate::dock::keep(&mut self.last, now.as_ref());
        let Some((row, details)) = &self.last else { return div() };
        let theme = store.theme();
        let m = &theme.metrics;
        let items = f.model.menu(row.id.clone());
        let details = details.clone();
        let address = &details.address;
        let button = |id, action, glyph| {
            let enabled = items.iter().any(|i| i.action == action && i.enabled);
            let store = self.store.clone();
            let key = row.id.clone();
            let address = address.clone();
            toolbar::tool(id, actions::label(action).0, glyph, m.h24, theme)
                .disabled(!enabled)
                .on_click(move |_, w, cx| {
                    if action == Action::CopyAddress {
                        actions::copy(&store.read(cx).features.forwards.clone(), key.clone(), address.clone(), cx)
                    } else {
                        actions::perform(&store, Listing::Page, &key, action, w, cx)
                    }
                })
                .build(theme)
        };
        let delete = items.iter().filter(|i| i.action == Action::Delete).cloned().collect::<Vec<_>>();
        let header = div()
            .h(px(m.h44))
            .flex_none()
            .flex()
            .items_center()
            .px(px(m.spacing[2]))
            .pr(px(m.h32))
            .gap(px(m.spacing[0]))
            .child(cells::toggle(&self.store, Listing::Page, row, cx))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .font_weight(ui::SEMIBOLD)
                    .text_size(px(m.title))
                    .child(row.title.clone()),
            )
            .child(ui::mark(t(kind_info(row.kind).1), theme))
            .child(button("detail-edit", Action::Edit, Glyph::PencilSimple))
            .child(actions::menu(&self.store, Listing::Page, &row.id, &delete).build(
                "detail-actions",
                toolbar::tool("detail-more", "ui-more", Glyph::DotsThree, m.h24, theme).trigger(theme),
                theme,
            ));
        let address_bar = div()
            .p(px(m.spacing[2]))
            .flex()
            .items_center()
            .gap(px(m.spacing[0]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.terminal_family.clone())
                    .bg(theme.color(Field))
                    .border(px(m.separator))
                    .border_color(theme.color(Border))
                    .rounded(px(m.radius))
                    .px(px(m.spacing[2]))
                    .h(px(m.h32))
                    .line_height(px(m.h32))
                    .child(address.clone()),
            )
            .child(button("detail-copy", Action::CopyAddress, Glyph::Copy))
            .when(items.iter().any(|i| i.action == Action::OpenInBrowser), |e| {
                e.child(button("detail-open", Action::OpenInBrowser, Glyph::Globe))
            });
        let mut body = ui::scroll("forward-detail", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical)
            .edge_fade(Panel, theme)
            .bg(theme.color(Panel))
            .child(address_bar);
        if let Some(reason) = details.reason {
            body = body.child(ui::error_text("forward-status-error", reason, theme).px(px(m.spacing[2])).pb(px(m.spacing[2])))
        }
        let group = |id, label, content| ui::detail_section(&self.store, id, label, None, content);
        if !row.received_rates.is_empty() {
            let chart = div().debug_selector(|| "forward-chart".into()).child(
                self.traffic
                    .clone()
                    .cached(gpui_kit::StyleRefinement::default().w_full().h(px(m.chart_height + m.h20))),
            );
            body = body.child(group("forward-traffic", t("ui-forward-traffic-history"), chart))
        }
        let counts = details.lines.iter().any(|l| l.id == "since");
        let lines = details.lines.into_iter().map(|l| {
            let access = l.id == "access";
            let line = ui::key_value_line(l.id, l.title, l.value, l.mono, theme);
            if access {
                ui::tooltip("forward-access-tip", t("ui-tip-forward-access"), line, theme).into_any_element()
            } else {
                line.into_any_element()
            }
        });
        let lines = div().children(lines).when(counts, |e| e.child(ui::Clock(1)));
        body = body.child(group("forward-values", t("ui-forwards-detail"), lines));
        let item = |time: String, text: String| {
            div()
                .flex()
                .gap(px(m.spacing[2]))
                .h(px(m.h28))
                .items_center()
                .child(div().text_color(theme.color(TextTertiary)).child(time))
                .child(div().flex_1().truncate().child(text))
        };
        if let Some(open) = details.open {
            let rows = details
                .connections
                .into_iter()
                .map(|r| item(r.opened, r.client).font_family(theme.terminal_family.clone()).child(r.traffic));
            body = body.child(group("forward-connections", open, div().children(rows)))
        }
        let events = details.events.into_iter().map(|r| item(r.time, r.text));
        body = body.child(group("forward-events", t("ui-forward-detail-events"), div().children(events)));
        div().flex().flex_col().size_full().text_size(px(m.body)).child(header).child(body)
    }
}
