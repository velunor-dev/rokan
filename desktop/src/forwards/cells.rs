//! Mirrors RokanViews/Forwards/ForwardCells.swift and ForwardSwitch.
use super::*;
use ui::table_layout::Column;

pub(super) fn is_on(snapshot: &ForwardsSnapshot, row: &ForwardRow) -> bool {
    snapshot.pending_switches.get(&row.id).copied().unwrap_or(row.state != State::Stopped)
}
pub(super) fn toggle(store: &Entity<Store>, list: Listing, row: &ForwardRow, cx: &App) -> impl IntoElement + use<> {
    let s = store.read(cx);
    let snap = &s.features.forwards.read(cx).snapshot;
    let disabled = row.state == State::Starting || snap.pending_switches.contains_key(&row.id);
    let store = store.clone();
    let id = row.id.clone();
    ui::toggle(
        row.title.clone(),
        is_on(snap, row),
        if disabled { ui::ButtonState::Disabled } else { Default::default() },
        s.theme(),
    )
    .on_change(move |on, _, w, cx| {
        cx.stop_propagation();
        actions::perform(&store, list, &id, if on { Action::Start } else { Action::Stop }, w, cx)
    })
}
pub(super) fn dot(state: State, theme: &Theme) -> AnyElement {
    let status = match state {
        State::Starting | State::Reconnecting => return ui::spinner(theme).into_any_element(),
        State::Running => ui::Status::Ok,
        State::Stopped => ui::Status::Offline,
        State::Failed => ui::Status::Warn,
    };
    ui::status_dot("status", status, theme).size(px(theme.metrics.spacing[2])).into_any_element()
}
pub(super) fn cell(page: &page::Page, (index, c): (usize, &Column), row: &ForwardRow, menu: &[ForwardMenuItem], cx: &App) -> Div {
    let store = &page.store;
    let list = page.list;
    let s = store.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let cell = div()
        .flex()
        .items_center()
        .flex_none()
        .h_full()
        .w(px(c.width))
        .overflow_hidden()
        .gap(px(m.spacing[0]));
    let cell = if c.id == "actions" {
        cell.justify_end().pr(px(m.spacing[0])).gap_0()
    } else {
        cell.px(px(m.spacing[1]))
    };
    let text = |value: &str| ui::clipped(("cell", index), value.to_owned(), theme).min_w_0();
    match c.id.as_str() {
        "toggle" => cell.child(toggle(store, list, row, cx)),
        "name" => cell.child(text(&row.title)),
        "kind" => {
            let (_, name, about) = kind_info(row.kind);
            cell.child(ui::tooltip("kind", t(about), ui::mark(t(name), theme), theme))
        }
        "listen" | "target" => cell
            .font_family(theme.terminal_family.clone())
            .child(text(if c.id == "listen" { &row.listen } else { &row.target })),
        "host" => cell
            .gap(px(m.spacing[2]))
            .text_color(theme.color(TextSecondary))
            .child(ui::status_dot(
                "status",
                if row.connected { ui::Status::Ok } else { ui::Status::Offline },
                theme,
            ))
            .child(text(&row.host)),
        "status" => {
            let warn = matches!(row.state, State::Failed | State::Reconnecting);
            cell.when(warn, |e| e.child(icon(Glyph::WarningFill, px(m.caption), theme.color(StatusWarn))))
                .child(
                    text(row.detail.as_ref().unwrap_or(&row.status))
                        .shown(row.status.clone())
                        .flex_1()
                        .when(warn, |e| e.text_color(theme.color(StatusWarn)))
                        .when(row.state == State::Stopped, |e| e.text_color(theme.color(TextSecondary))),
                )
                .when(row.state == State::Failed, |e| {
                    let store = store.clone();
                    let id = row.id.clone();
                    e.child(
                        ui::button(t("ui-retry"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                            .on_click(move |_, w, cx| actions::perform(&store, list, &id, Action::Start, w, cx))
                            .build(theme),
                    )
                })
        }
        "actions" if row.state == State::Running => {
            let mut cell = cell;
            for (action, glyph) in [
                (Action::CopyAddress, Glyph::Copy),
                (Action::OpenInBrowser, Glyph::Globe),
                (Action::Edit, Glyph::PencilSimple),
            ] {
                let Some(item) = menu.iter().find(|i| i.action == action) else { continue };
                let (key, name) = actions::label(action);
                let id = row.id.clone();
                let store = store.clone();
                cell = cell.child(
                    ui::tool_button(name, key, glyph, m.h24, theme)
                        .disabled(!item.enabled)
                        .on_click(move |_, w, cx| {
                            cx.stop_propagation();
                            actions::perform(&store, list, &id, action, w, cx)
                        })
                        .build(theme),
                )
            }
            cell.child(actions::menu(store, list, &row.id, menu).build(
                "row-more",
                ui::tool_button("forward-more", "ui-more", Glyph::DotsThree, m.h24, theme).trigger(theme),
                theme,
            ))
        }
        _ => cell,
    }
}
