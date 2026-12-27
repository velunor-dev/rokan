//! What stands above the table: the title with the switch between all costs and those that need action, the totals, and
//! the line on the rates they were converted with. Totals in several currencies wrap; an amount is never cut off.
use super::*;

pub(super) const FIGURE: f32 = 20.;

impl page::Page {
    pub(super) fn toolbar(&self, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let f = s.features.costs.read(cx);
        let snap = &f.snapshot;
        let bar = div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(m.h44))
            .px(px(m.spacing[3]))
            .gap(px(m.spacing[2]))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.color(TextEmphasis))
                    .text_size(px(m.title))
                    .font_weight(ui::SEMIBOLD)
                    .child(snap.title.clone()),
            );
        if !snap.loaded {
            return bar;
        }
        let records = snap.scope != CostScope::Unrecorded && snap.total > 0;
        let model = f.model.clone();
        let choices = [(snap.scopes[0].title.clone(), snap.total), (t("ui-costs-todo"), snap.todo)]
            .map(|(title, count)| ui::Choice::new(title).detail(count.to_string()))
            .into();
        let add = ui::button(t("ui-fw-add"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
            .id("costs-add")
            .icon(Glyph::Plus)
            .build(theme)
            .trigger(theme)
            .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(TextSecondary)));
        let look_up = f.model.clone();
        bar.when(records, |e| {
            e.child(ui::seg_control(
                "costs-todo",
                choices,
                snap.todo_only as usize,
                ui::ControlSize::Regular,
                theme,
                move |i, _, _| model.set_todo(*i == 1),
            ))
        })
        .child(div().flex_1())
        .when(snap.scope != CostScope::Unrecorded, |e| {
            e.child(actions::add_menu(&self.store).build("costs-add-menu", add, theme))
        })
        .when(records, |e| {
            e.child(
                ui::icon_button(t("ui-costs-look-up-all"), Glyph::ArrowClockwise, ui::IconButtonSize::Toolbar)
                    .id("costs-look-up-all")
                    .frame(m.h32, m.radius)
                    .look(ui::IconLook::Tool)
                    .busy(snap.refreshing)
                    .on_click(move |_, _, _| look_up.look_up_all())
                    .build(theme),
            )
        })
    }

    pub(super) fn summary(&self, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let sum = |(i, sum): (usize, &CostSum)| {
            div()
                .debug_selector(move || format!("cost-sum-{i}"))
                .flex_1()
                .min_w_0()
                .px(px(m.spacing[3]))
                .py(px(10. * m.scale))
                .when(i > 0, |e| e.border_l(px(m.separator)).border_color(theme.color(Hairline)))
                .child(
                    div()
                        .text_size(px(m.caption))
                        .line_height(px(m.spacing[3]))
                        .text_color(theme.color(TextTertiary))
                        .child(sum.title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap_x(px(m.spacing[1]))
                        .mt(px(2. * m.scale))
                        .child(
                            div()
                                .font_features(ui::numeric())
                                .font_weight(ui::SEMIBOLD)
                                .text_size(px(if sum.compact { m.title } else { FIGURE * m.scale }))
                                .line_height(px(m.h28))
                                .text_color(theme.color(TextEmphasis))
                                .child(sum.value.clone()),
                        )
                        .children(
                            sum.note
                                .clone()
                                .map(|note| div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(note)),
                        ),
                )
        };
        div()
            .flex()
            .flex_none()
            .bg(theme.color(Panel))
            .border_b(px(m.separator))
            .border_color(theme.color(Hairline))
            .children(s.features.costs.read(cx).snapshot.summary.iter().enumerate().map(sum))
    }

    pub(super) fn note(&self, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let note = &s.features.costs.read(cx).snapshot.note;
        let text = |id: &'static str, text: &str| ui::clipped(id, text.to_owned(), theme).min_w_0();
        let trigger = ui::button(note.currency.clone(), ui::ButtonKind::Text, ui::ControlSize::Compact)
            .id("costs-currency")
            .build(theme)
            .trigger(theme)
            .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(TextSecondary)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.spacing[3]))
            .h(px(m.h32))
            .pl(px(m.spacing[3]))
            .pr(px(m.spacing[0]))
            .bg(theme.color(Panel))
            .map(|row| ui::row_rule(row, theme))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .child(text("costs-rates", &note.rates.text).text_color(theme.color(tone(note.rates.tone))))
            .children(note.skipped.as_ref().map(|skipped| text("costs-skipped", skipped)))
            .child(div().flex_1())
            .child(self.currencies(note).build("costs-currency-menu", trigger, theme))
    }

    fn currencies(&self, note: &CostNote) -> ui::Menu {
        let mut items: Vec<_> = note
            .choices
            .iter()
            .map(|choice| {
                let (store, code) = (self.store.clone(), choice.code.clone());
                let mut item = ui::MenuItem::choice(choice.title.clone(), choice.chosen, move |_, cx| {
                    let currency = match code.clone() {
                        Some(code) => CostCurrency::Code { code },
                        None => CostCurrency::None,
                    };
                    let s = store.read(cx);
                    let (settings, feature) = (s.core().settings(), s.features.costs.clone());
                    CostsStore::run(&feature, cx, async move { settings.set_cost_currency(currency).await })
                });
                item.separator = choice.code.is_none();
                item
            })
            .collect();
        let mut other = ui::MenuItem::choice(t("ui-costs-other-currency"), false, |w, cx| {
            let category = Some(SECTION.id.into());
            w.dispatch_action(Box::new(crate::shortcuts::OpenSettings { category }), cx)
        });
        other.id = Some("costs-other-currency".into());
        let last = items.len() - 1;
        items.insert(last, other);
        ui::menu(items)
    }
}
