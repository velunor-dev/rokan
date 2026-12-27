//! Mirrors RokanViews/Overview/ColumnChooser.swift and TableColumns.swift ColumnRecord.
//! While every host has a card there is no table, and the panel has only what applies to the cards, with the
//! columns that they read. Their order means nothing there, so they do not move.
use super::*;
use gpui_kit::base::FocusTrapElement as _;
use rokan_app::settings::{ColumnsEdit, TableState};
use std::collections::HashMap;
use ui::table_layout::{Column, merge};

pub fn resolve_columns(defs: &[rokan_app::hosts::ColumnDef], table: Option<&TableState>, scale: f32) -> Vec<Column> {
    let mut cols = merge(defs, table.map(|t| t.columns.clone()).unwrap_or_default());
    if let Some(i) = cols.iter().position(|c| c.id == "actions") {
        let mut c = cols.remove(i);
        c.visible = true;
        cols.push(c);
    }
    for c in &mut cols {
        c.width *= scale
    }
    cols
}
pub(super) fn merged(s: &Store) -> Vec<Column> {
    resolve_columns(&s.hosts().columns, s.core().settings().table("hosts".into()).as_ref(), 1.)
}
pub(super) fn edit(store: &Entity<Store>, edit: ColumnsEdit, cx: &mut App) {
    let s = store.read(cx);
    let write = s.core().settings().edit_columns("hosts".into(), s.hosts().columns.clone(), edit);
    s.overview.clone().update(cx, |a, cx| a.run(async move { write.wait().await }, cx));
}
pub(super) fn arrange(s: &Store, from: &str, to: &str) -> ColumnsEdit {
    let mut order: Vec<_> = merged(s).into_iter().map(|c| c.id).collect();
    if let (Some(i), Some(j)) = (order.iter().position(|id| id == from), order.iter().position(|id| id == to)) {
        let item = order.remove(i);
        order.insert(j, item)
    }
    ColumnsEdit::Arrange {
        order,
        resized: HashMap::new(),
    }
}
pub(super) fn movable(axis: gpui_kit::Axis, store: &Entity<Store>, theme: &Theme) -> ui::DragList<String> {
    let store = store.clone();
    ui::DragList::new(
        if axis == gpui_kit::Axis::Horizontal {
            "header-columns"
        } else {
            "chooser-columns"
        },
        axis,
        theme,
        move |(from, to): &(String, String), _, cx| edit(&store, arrange(store.read(cx), from, to), cx),
    )
}
fn snapped(width: f32, min: u32) -> u32 {
    ((width / 8.).round() as u32).max(min.div_ceil(8)) * 8
}
impl HostsView {
    fn resize(&self, resized: HashMap<String, u32>, cx: &mut App) {
        let order = merged(self.store.read(cx)).into_iter().map(|c| c.id).collect();
        edit(&self.store, ColumnsEdit::Arrange { order, resized }, cx)
    }
    fn fit_visible(&self, w: &Window, cx: &mut App) {
        let s = self.store.read(cx);
        let m = &s.theme().metrics;
        let mut resized = HashMap::new();
        for c in &self.columns {
            if c.id == "actions" {
                continue;
            }
            let mut width = measure(c.title.clone().into(), m.caption, w) + 3. * m.spacing[1];
            let mut measured = false;
            for row in self.visible.borrow().iter() {
                if let Some(text) = cells::text(row, &c.id) {
                    width = width.max(measure(text.into(), m.body, w) + 3. * m.spacing[1] + if c.id == "name" { m.icon } else { 0. });
                    measured = true
                }
            }
            if measured {
                resized.insert(c.id.clone(), snapped(width / m.scale, c.min));
            }
        }
        self.resize(resized, cx)
    }
    pub(super) fn handle(&self, c: &Column, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let scale = m.scale;
        let min = c.min;
        let id = c.id.clone();
        let max = m.sheet_width;
        ui::splitter(c.title.clone(), gpui_kit::Axis::Horizontal, c.width / max, max, theme)
            .step(m.spacing[1] / max)
            .limits(min as f32 * scale / max..=1.)
            .on_preview(cx.listener({
                let id = id.clone();
                move |s, value: &f32, _, cx| {
                    s.preview = Some((id.clone(), *value * max));
                    cx.notify()
                }
            }))
            .on_change(cx.listener(move |s, value: &f32, _, cx| {
                s.preview = None;
                s.resize([(id.clone(), snapped(*value * max / scale, min))].into(), cx);
                cx.notify()
            }))
            .build()
            .absolute()
            .right_0()
            .h_full()
    }
    pub(super) fn chooser(&self, theme: &Theme, popup: ui::motion::Popup, w: &gpui_kit::Window, cx: &Context<Self>) -> AnyElement {
        let m = &theme.metrics;
        let s = self.store.read(cx);
        let open = self.chooser;
        let table = self.cards.is_none() || s.hosts().shown > 0;
        let mut list = ui::scroll("columns-list", div().flex_initial().min_h_0(), ui::ScrollAxis::Vertical)
            .when(!open, |e| e.overflow_hidden())
            .child(
                div()
                    .h(px(m.h28))
                    .whitespace_nowrap()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t(if table { "ui-host-columns" } else { "ui-columns-visible" })),
            );
        let columns = movable(gpui_kit::Axis::Vertical, &self.store, theme);
        for c in merged(s)
            .into_iter()
            .filter(|c| c.id != "actions" && !c.title.is_empty() && (table || desktops::reads(&c.id)))
        {
            let store = self.store.clone();
            let id = c.id.clone();
            let fixed = c.priority == 0;
            let check = ui::labeled_checkbox(
                c.title.clone(),
                c.visible,
                false,
                if fixed || !open { ui::ButtonState::Disabled } else { ui::ButtonState::Normal },
                theme,
            )
            .on_change(move |_, _, _, cx| {
                edit(
                    &store,
                    ColumnsEdit::Visible {
                        id: id.clone(),
                        on: !c.visible,
                    },
                    cx,
                )
            });
            let item = columns.item(c.id.clone());
            let grip = ui::control(
                (gpui_kit::ElementId::from(gpui_kit::SharedString::from(c.id.clone())), "grip"),
                c.title.clone(),
                theme,
            )
            .disabled(!open)
            .aria_keyshortcuts("Alt+ArrowUp Alt+ArrowDown")
            .w(px(m.icon_small))
            .h(px(m.h24))
            .cursor(gpui_kit::CursorStyle::OpenHand)
            .child(ui::drag_grip(theme));
            let grip = grip.when(open, |e| item.handle(e));
            list = list.child(
                item.row(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(m.spacing[1]))
                        .h(px(m.h28))
                        .when(table, |e| e.child(grip))
                        .child(check)
                        .when(fixed, |e| {
                            e.child(div().flex_1()).child(
                                div()
                                    .text_size(px(m.caption))
                                    .text_color(theme.color(TextTertiary))
                                    .child(t("ui-columns-fixed")),
                            )
                        }),
                ),
            );
        }
        let grouped = s.hosts().grouped;
        let a = s.overview.clone();
        let group = ui::labeled_checkbox(
            t("ui-columns-grouped"),
            grouped,
            false,
            if open { ui::ButtonState::Normal } else { ui::ButtonState::Disabled },
            theme,
        )
        .on_change(move |_, _, _, cx| {
            a.update(cx, |s, cx| {
                let hosts = s.core.hosts();
                s.run(async move { hosts.set_grouped(!grouped).await }, cx)
            })
        });
        let settings = s.core().settings();
        let cards = settings.desktop_cards();
        let windows = !s.core().desktops().hosts().is_empty();
        let state = if open { ui::ButtonState::Normal } else { ui::ButtonState::Disabled };
        let option = ui::toggle(t("desktop-cards-option"), cards, state, theme).on_change(move |on, _, _, _| settings.set_desktop_cards(on));
        let caption = |text| div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(t(text));
        let desktops = ui::vstack(m.spacing[0])
            .flex_none()
            .pb(px(m.spacing[1]))
            .mb(px(m.spacing[1]))
            .border_b(px(m.separator))
            .border_color(theme.color(Separator))
            .child(
                ui::hstack(m.spacing[1])
                    .min_h(px(m.h28))
                    .child(div().flex_1().min_w_0().child(t("desktop-cards-option")))
                    .child(option),
            )
            .child(caption("desktop-metrics-note"));
        let reset = ui::button(t("ui-columns-reset"), ui::ButtonKind::Text, ui::ControlSize::Compact)
            .id("columns-reset")
            .disabled(!open)
            .on_click(cx.listener(|s, _, _, cx| edit(&s.store, ColumnsEdit::Reset, cx)))
            .build(theme);
        let fit = ui::button(t("ui-host-size-columns"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
            .id("columns-fit")
            .disabled(!open)
            .on_click(cx.listener(|s, _, w, cx| s.fit_visible(w, cx)))
            .build(theme);
        let panel = ui::floating(theme)
            .relative()
            .top(px(popup.offset))
            .opacity(popup.opacity)
            .max_h(crate::frame::inner_size(w).height - px(2. * m.spacing[2]))
            .min_w(px((m.sidebar_width + 2. * m.spacing[1]) * popup.scale))
            .focus_trap("overview-columns-panel", &self.chooser_focus)
            .tab_group()
            .role(gpui_kit::Role::Group)
            .aria_label(t("ui-columns"))
            .debug_selector(|| "overview-columns-panel".into())
            .when(open, |e| e.occlude())
            .p(px(m.spacing[1]))
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.close_columns(w, cx)))
            .when(windows, |e| e.child(desktops))
            .child(list.child(group))
            .when(table, |e| e.child(div().flex().flex_none().justify_between().child(reset).child(fit)));
        let place = crate::frame::popup(self.chooser_at, gpui_kit::Anchor::TopLeft, px(m.spacing[2]), panel, w);
        gpui_kit::deferred(place).into_any_element()
    }
}
