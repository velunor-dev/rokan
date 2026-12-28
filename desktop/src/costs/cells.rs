//! The cells of a row, and the buttons at its end. «Renewed» and the lookup stay where they are due; the others show for
//! the row under the pointer and the selected one.
use super::*;
use ui::table_layout::Column;

pub(super) fn amount(column: &str) -> bool {
    matches!(column, "price" | "monthly")
}

pub(super) fn cell((index, c): (usize, &Column), row: &CostRow, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let cell = div()
        .flex()
        .items_center()
        .flex_none()
        .h_full()
        .w(px(c.width))
        .overflow_hidden()
        .px(px(m.spacing[1]))
        .gap(px(m.spacing[1]))
        .when(amount(&c.id), |e| e.justify_end())
        .font_features(ui::numeric());
    let text = |value: &str, ink| ui::clipped(("cell", index), value.to_owned(), theme).min_w_0().text_color(theme.color(ink));
    match c.id.as_str() {
        "name" => cell
            .child(icon(kind_icon(row.kind), px(m.icon_small), theme.color(Icon)).flex_none())
            .child(text(&row.name, Text))
            .children(
                row.hosts
                    .clone()
                    .map(|hosts| div().flex_none().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(hosts)),
            )
            .children(row.mark.clone().map(|mark| {
                let glyph = icon(Glyph::Warning, px(m.icon_small), theme.color(StatusWarn));
                ui::tooltip("mark", mark, glyph, theme).flex_none()
            })),
        "vendor" => cell.child(text(&row.vendor, TextTertiary)),
        "price" => cell.child(text(&row.price.text, tone(row.price.tone)).debug_selector(|| "cost-price".into())),
        "monthly" => cell.child(text(&row.monthly, TextTertiary)),
        "due" => cell.child(text(&row.due.text, tone(row.due.tone))),
        "left" => cell.child(text(&row.left.text, tone(row.left.tone))),
        "renewal" => cell.child(text(&row.renewal, TextTertiary)),
        _ => cell,
    }
}

pub(super) fn actions(store: &Entity<Store>, row: &CostRow, active: bool, cx: &App) -> impl IntoElement + use<> {
    let theme = store.read(cx).theme();
    let m = &theme.metrics;
    let (owner, id) = (store.clone(), row.id.clone());
    let first = match row.action {
        Some(CostAction::Renew) => ui::button(t("ui-costs-renewed"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
            .id("cost-renew")
            .on_click(move |_, w, cx| actions::act(&owner, &id, CostAction::Renew, w, cx))
            .build(theme)
            .into_any_element(),
        Some(CostAction::LookUp) => ui::tool_button("cost-look-up", "ui-costs-look-up", Glyph::ArrowClockwise, m.h24, theme)
            .on_click(move |_, w, cx| actions::act(&owner, &id, CostAction::LookUp, w, cx))
            .build(theme)
            .into_any_element(),
        None => ui::tool_button("cost-edit", "ui-host-action-edit", Glyph::PencilSimple, m.h24, theme)
            .on_click(move |_, w, cx| actions::edit(&owner, &id, w, cx))
            .build(theme)
            .into_any_element(),
    };
    let model = store.read(cx).core().costs();
    let id = row.id.clone();
    let cell = div()
        .absolute()
        .top_0()
        .right_0()
        .h_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(m.spacing[0]))
        .px(px(m.spacing[1]))
        .capture_any_mouse_down(move |_, _, _| model.select(Some(id.clone())))
        .child(first)
        .child(actions::more("cost-more", store, &row.id, &row.actions, cx));
    ui::hover_actions(cell, active || row.action.is_some(), theme)
}
