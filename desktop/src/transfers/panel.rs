//! Mirrors TransfersPanel.swift and OverviewBottom.TransfersColumn. The transfers button of the top bar lists the overview
//! column in a popover, where each row carries its actions and a row or the footer closes the popover to open the page.
use super::*;
pub(super) fn summary(h: &TransferHeader, theme: &Theme) -> Div {
    div()
        .px(px(theme.metrics.spacing[2]))
        .h(px(theme.metrics.h28))
        .text_size(px(theme.metrics.caption))
        .text_color(theme.color(TextSecondary))
        .child(h.summary.clone())
}
pub(super) fn overview_meta(r: &TransferRow) -> String {
    match r.state {
        TransferState::Running => match (r.percent, r.speed.is_empty()) {
            (Some(p), false) => format!("{p}% · {}", r.speed),
            (Some(p), true) => format!("{p}%"),
            (None, false) => r.speed.clone(),
            (None, true) => r.status.clone(),
        },
        TransferState::Done if r.finished.is_some() => format!("{} · {}", r.size, r.done_at),
        _ => r.status.clone(),
    }
}

pub fn overview_column(store: &Entity<Store>, stacked: bool, cx: &App) -> Div {
    column(store, stacked, None, cx)
}
pub fn popover(store: &Entity<Store>, p: &ui::motion::Popup, popup: Entity<base::PopoverState>, cx: &App) -> Div {
    let s = store.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let core = s.core().clone();
    let all = ui::button(t("ui-about-view-all"), ui::ButtonKind::Text, ui::ControlSize::Compact)
        .id("transfers-view-all")
        .on_click({
            let popup = popup.clone();
            move |_, w, cx| {
                popup.update(cx, |p, cx| p.dismiss(w, cx));
                core.navigate(AppPage::Transfers)
            }
        })
        .build(theme)
        .w_full();
    let footer = div()
        .flex_none()
        .p(px(m.spacing[0]))
        .border_t(px(m.separator))
        .border_color(theme.color(Hairline))
        .child(all);
    ui::popover_panel(column(store, true, Some(popup), cx).child(footer), p, theme)
}
fn column(store: &Entity<Store>, stacked: bool, popup: Option<Entity<base::PopoverState>>, cx: &App) -> Div {
    let s = store.read(cx);
    let tr = s.features.transfers.read(cx);
    let h = &tr.header;
    let theme = s.theme();
    let m = &theme.metrics;
    let queue = tr.model.clone();
    let id = if popup.is_some() { "transfers-popover" } else { "overview-transfers" };
    let column = div()
        .debug_selector(move || id.into())
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.color(Panel))
        .child(
            ui::panel_header(theme)
                .when(!stacked, |e| e.pr(px(m.h32 * 2. + m.spacing[1])))
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(t("ui-nav-transfers"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(label_count("ui-host-transfer-count".into(), h.running)),
                )
                .child(
                    ui::icon_button(t("ui-transfers-pause-all"), Icon::Pause, ui::IconButtonSize::Inline)
                        .state(if h.pausable == 0 {
                            ui::ButtonState::Disabled
                        } else {
                            ui::ButtonState::Normal
                        })
                        .on_click(move |_, _, _| queue.pause_all())
                        .build(theme),
                ),
        );
    if h.total == 0 {
        return column.child(
            ui::empty_state(None, t("ui-transfers-empty"), None, theme)
                .size_full()
                .flex_1()
                .debug_selector(move || format!("{id}-empty")),
        );
    }
    let store = store.clone();
    column.child(
        ui::uniform_list("overview-transfer-list", h.overview.shown_count as usize, move |range, _, cx| {
            let s = store.read(cx);
            let tr = s.features.transfers.read(cx);
            range
                .filter_map(|i| tr.row(None, i as u32, |r| overview_line(s, tr, i, r, popup.as_ref())))
                .collect::<Vec<_>>()
        })
        .flex_1()
        .min_h_0(),
    )
}
fn overview_line(s: &Store, tr: &TransfersStore, i: usize, r: &TransferRow, popup: Option<&Entity<base::PopoverState>>) -> base::Button {
    let theme = s.theme();
    let m = &theme.metrics;
    let id = r.id.clone();
    let core = s.core().clone();
    let model = tr.model.clone();
    let meta = overview_meta(r);
    let name = if popup.is_some() { "popover-transfer" } else { "overview-transfer" };
    let popup = popup.cloned();
    ui::control(format!("{name}-{id}"), format!("{} {meta}", r.name), theme)
        .font_features(ui::numeric())
        .relative()
        .w_full()
        .h(px(m.h28))
        .px(px(m.spacing[2]))
        .gap(px(m.spacing[1]))
        .hover(|e| e.bg(theme.color(HoverRow)))
        .when_some(r.percent.filter(|_| r.finished.is_none()), |e, p| {
            e.child(
                div()
                    .debug_selector(move || format!("overview-progress-{i}"))
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(gpui_kit::relative(p as f32 / 100.))
                    .bg(theme.color(ChartBlue).opacity(0.08)),
            )
        })
        .child(icon(
            if r.direction == TransferDirection::Download {
                Icon::ArrowLineDown
            } else {
                Icon::ArrowLineUp
            },
            px(m.icon_small),
            theme.color(TextTertiary),
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_ellipsis_middle()
                .text_size(px(m.body))
                .text_color(theme.color(Text))
                .child(r.name.clone()),
        )
        .child(
            div()
                .flex_none()
                .truncate()
                .max_w(px(m.dock_min))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(meta),
        )
        .when(popup.is_some(), |e| {
            let buttons = actions::buttons(&s.features.transfers, r, theme);
            e.pr(px(m.spacing[0]))
                .child(ui::row_actions(div().flex().flex_none().children(buttons), true, theme))
        })
        .on_click(move |_, w, cx| {
            if let Some(popup) = &popup {
                popup.update(cx, |p, cx| p.dismiss(w, cx))
            }
            model.reveal(id.clone());
            core.navigate(AppPage::Transfers)
        })
}
pub fn sidebar_footer(s: &Store, _: &Window, cx: &App) -> Option<AnyElement> {
    let header = &s.features.transfers.read(cx).header;
    let r = header.first_running.as_ref()?;
    let theme = s.theme();
    let m = &theme.metrics;
    let core = s.core().clone();
    Some(
        ui::control("sidebar-transfer", r.name.clone(), theme)
            .font_features(ui::numeric())
            .debug_selector(|| "sidebar-transfer".into())
            .flex_col()
            .flex_none()
            .w_full()
            .gap(px(m.spacing[1]))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(m.spacing[1]))
                    .child(div().min_w_0().flex_1().truncate().child(r.name.clone()))
                    .child(r.percent.map_or_else(|| r.status.clone(), |p| format!("{p}%"))),
            )
            .when_some(r.percent, |e, p| {
                e.child(
                    ui::meter::colored_bar(p as f64 / 100., Text, theme)
                        .h(px(m.progress_height + m.accent_line))
                        .debug_selector(|| "sidebar-transfer-bar".into()),
                )
            })
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(header.running_text.clone()),
            )
            .on_click(move |_, _, _| core.navigate(AppPage::Transfers))
            .into_any_element(),
    )
}
