//! Mirrors TransfersToolbar.swift and TransfersPageModel choices.
use super::*;
pub(super) fn bar(store: &Entity<Store>, cx: &App) -> Div {
    let s = store.read(cx);
    let tr = &s.features.transfers;
    let model = tr.read(cx);
    let h = &model.header;
    let theme = s.theme();
    let m = &theme.metrics;
    let mut bar = div()
        .flex()
        .items_center()
        .h(px(m.h40))
        .px(px(m.spacing[1]))
        .gap(px(m.spacing[1]))
        .text_size(px(m.caption))
        .child(div().flex_none().text_size(px(m.title)).font_weight(ui::SEMIBOLD).child(t("ui-nav-transfers")));
    bar = bar.child(ui::clipped("transfer-summary", h.toolbar_summary.clone(), theme).flex_1().min_w_0());
    for (key, choices, value) in [
        ("ui-transfers-parallel", transfer_parallel_choices(), h.parallel),
        ("ui-transfers-rate", transfer_rate_choices(), h.rate),
    ] {
        let parallel = key == "ui-transfers-parallel";
        let items = choices
            .iter()
            .map(|&n| {
                ui::Choice::new(if parallel {
                    label_count("ui-transfers-parallel-n".into(), n)
                } else {
                    transfer_rate_text(n)
                })
            })
            .collect();
        let owner = tr.clone();
        bar = bar.child(ui::dropdown(
            t(key),
            items,
            choices.iter().position(|n| *n == value).unwrap_or_default(),
            theme,
            move |i, _, cx| {
                let n = choices[*i];
                owner.update(cx, |s, cx| {
                    let model = s.model.clone();
                    s.run(async move { if parallel { model.set_parallel(n).await } else { model.set_rate(n).await } }, cx)
                })
            },
        ))
    }
    let queue = model.model.clone();
    bar.child(actions::bulk(model, theme)).child(
        ui::button(t("ui-transfers-clear-finished"), ui::ButtonKind::Text, ui::ControlSize::Compact)
            .disabled(h.done == 0)
            .on_click(move |_, _, _| queue.clear_finished())
            .build(theme),
    )
}
