//! The costs of one host in the inspector of the overview: what its heading says, the button beside that, and the lines.
//! With several records each has a line of its own with its name and button.
use super::*;

pub(crate) struct HostSection {
    pub meta: String,
    pub action: Option<AnyElement>,
    pub body: AnyElement,
}

fn edit(id: SharedString, store: &Entity<Store>, cost: &HostCost, theme: &Theme) -> AnyElement {
    let (store, cost) = (store.clone(), cost.id.clone());
    ui::icon_button(t("ui-host-action-edit"), Glyph::PencilSimple, ui::IconButtonSize::Inline)
        .id(id)
        .on_click(move |_, w, cx| actions::edit(&store, &cost, w, cx))
        .build(theme)
        .into_any_element()
}

pub(crate) fn host(store: &Entity<Store>, connection: &str, cx: &App) -> Option<HostSection> {
    let s = store.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let HostCosts { meta, entries } = s.features.costs.read(cx).model.for_host(connection.into())?;
    let action = match entries.as_slice() {
        [] => {
            let (store, connection) = (store.clone(), connection.to_owned());
            let add = ui::button(t("ui-fw-add"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                .id("host-cost-add")
                .on_click(move |_, w, cx| {
                    let connection = Some(connection.clone());
                    actions::open(&store, CostFormStart::Host { connection }, w, cx)
                })
                .build(theme);
            Some(add.into_any_element())
        }
        [entry] => Some(edit("host-cost-edit".into(), store, entry, theme)),
        _ => None,
    };
    let entry = |(i, entry): (usize, &HostCost)| {
        let name = (!entry.name.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .h(px(m.h28))
                .child(
                    ui::clipped(("host-cost-name", i), entry.name.clone(), theme)
                        .flex_1()
                        .min_w_0()
                        .font_weight(ui::MEDIUM)
                        .text_color(theme.color(TextEmphasis)),
                )
                .child(edit(format!("host-cost-edit-{i}").into(), store, entry, theme))
        });
        let facts = entry.facts.iter().enumerate();
        div()
            .children(name)
            .children(facts.map(|(j, line)| fact(format!("host-cost-{i}-{j}"), line, theme)))
    };
    let body = div()
        .when(!entries.is_empty(), |e| e.px(px(m.spacing[2])).py(px(m.spacing[0])))
        .children(entries.iter().enumerate().map(entry))
        .into_any_element();
    Some(HostSection { meta, action, body })
}
