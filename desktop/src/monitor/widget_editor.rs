//! Mirrors RokanViews/Monitor/WidgetEditor.swift. Ignore overlapping writes and retain the pending layout.
use super::*;
use store::MonitorStore;

const AVAILABLE: [&str; 10] = ["cpu", "memory", "disk", "network", "load", "processes", "io", "latency", "forwards", "swap"];
const STYLES: [(WidgetStyle, Glyph, &str); 4] = [
    (WidgetStyle::Bar, Glyph::ChartBar, "ui-widgets-bar"),
    (WidgetStyle::Ring, Glyph::RadioButton, "ui-widgets-ring"),
    (WidgetStyle::Line, Glyph::ChartLine, "ui-widgets-line"),
    (WidgetStyle::Value, Glyph::Hash, "ui-widgets-value"),
];

pub fn move_to(items: &mut Vec<MonitorWidget>, from: &str, to: &str) {
    let index = |id: &str| items.iter().position(|w| w.id == id);
    if let (Some(a), Some(b)) = (index(from), index(to)) {
        let item = items.remove(a);
        items.insert(b, item);
    }
}
impl MonitorStore {
    pub fn items(&self) -> Vec<MonitorWidget> {
        self.widgets
            .pending
            .as_ref()
            .and_then(|p| p.downcast_ref::<Option<Vec<MonitorWidget>>>())
            .and_then(Clone::clone)
            .unwrap_or_else(|| self.settings.monitor_widgets())
    }
    pub fn save_widgets(&mut self, items: Option<Vec<MonitorWidget>>, cx: &mut Context<Self>) {
        if self.widgets.pending.is_some() {
            return;
        }
        self.widgets.pending = Some(Box::new(items.clone()));
        self.widgets.error = None;
        let settings = self.settings.clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = settings.set_monitor_widgets(items).await;
            let _ = weak.update(cx, |s, cx| {
                s.widgets.pending = None;
                s.widgets.error = result.err().map(|e| e.to_string());
                cx.notify()
            });
        })
        .detach()
    }
    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Vec<MonitorWidget>)) {
        let mut items = self.items();
        change(&mut items);
        self.save_widgets(Some(items), cx)
    }
}

pub fn movable(model: &Entity<MonitorStore>, theme: &Theme) -> ui::DragList<String> {
    let model = model.clone();
    ui::DragList::new("widgets", gpui_kit::Axis::Vertical, theme, move |(from, to): &(String, String), _, cx| {
        model.update(cx, |s, cx| s.edit(cx, |items| move_to(items, from, to)))
    })
}

pub fn header(model: &Entity<MonitorStore>, theme: &Theme) -> Div {
    let reset = model.clone();
    let done = model.clone();
    div()
        .flex()
        .items_center()
        .px(px(theme.metrics.spacing[1]))
        .gap(px(theme.metrics.spacing[1]))
        .h(px(theme.metrics.h40))
        .flex_none()
        .child(
            div()
                .flex_1()
                .truncate()
                .font_weight(crate::ui::SEMIBOLD)
                .text_size(px(theme.metrics.title))
                .child(t("ui-widgets-edit")),
        )
        .child(
            ui::button(t("ui-widgets-reset"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                .on_click(move |_, _, cx| reset.update(cx, |s, cx| s.save_widgets(None, cx)))
                .build(theme),
        )
        .child(
            ui::button(t("ui-done"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                .id("widgets-done")
                .on_click(move |_, _, cx| {
                    done.update(cx, |s, cx| {
                        s.editing = false;
                        cx.notify()
                    })
                })
                .build(theme),
        )
}

pub fn heading(index: usize, items: &[MonitorWidget], value: Option<Div>, fixed: bool, model: &Entity<MonitorStore>, theme: &Theme) -> Div {
    let widget = &items[index];
    let name = widget_title(&widget.id);
    let m = &theme.metrics;
    let mut moves = vec![];
    for (n, key, glyph) in [
        (index.checked_sub(1), "ui-move-up-named", Glyph::ArrowUp),
        (Some(index + 1), "ui-move-down-named", Glyph::ArrowDown),
    ] {
        if let Some(other) = n.and_then(|n| items.get(n)) {
            let model = model.clone();
            let (from, to) = (widget.id.clone(), other.id.clone());
            moves.push(ui::MenuItem::new(tf(key, &[("name", Arg::Str(name.clone()))]), glyph, move |_, cx| {
                model.update(cx, |s, cx| s.edit(cx, |items| move_to(items, &from, &to)))
            }));
        }
    }
    let grip = ui::menu(moves).build(
        "widget-move",
        ui::control("widget-grip", name.clone(), theme)
            .w(px(m.icon_small))
            .h(px(m.h24))
            .child(ui::drag_grip(theme)),
        theme,
    );
    let selected = STYLES.iter().position(|v| v.0 == widget.style).unwrap();
    let style_id = widget.id.clone();
    let remove_id = widget.id.clone();
    let change = model.clone();
    let remove = model.clone();
    let styles = ui::seg_control(
        "widget-style",
        STYLES.map(|(_, icon, key)| ui::Choice::new(t(key)).icon(icon).disabled(fixed)).into(),
        selected,
        ui::ControlSize::Compact,
        theme,
        move |i, _, cx| {
            change.update(cx, |s, cx| {
                s.edit(cx, |items| {
                    if let Some(w) = items.iter_mut().find(|w| w.id == style_id) {
                        w.style = STYLES[*i].0;
                    }
                })
            })
        },
    );
    let close = ui::icon_button(
        tf("ui-widgets-remove", &[("name", Arg::Str(name.clone()))]),
        Glyph::X,
        ui::IconButtonSize::Inline,
    )
    .on_click(move |_, _, cx| remove.update(cx, |s, cx| s.edit(cx, |items| items.retain(|w| w.id != remove_id))))
    .build(theme);
    ui::panel_header(theme)
        .child(grip)
        .child(div().truncate().font_weight(crate::ui::SEMIBOLD).child(name))
        .child(
            div()
                .flex_1()
                .truncate()
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .children(value),
        )
        .child(styles)
        .child(close)
}
pub fn extras(items: &[MonitorWidget], model: &Entity<MonitorStore>, theme: &Theme) -> Div {
    let extra: Vec<_> = AVAILABLE.into_iter().filter(|id| !items.iter().any(|v| v.id == *id)).collect();
    if extra.is_empty() {
        return div();
    }
    let m = &theme.metrics;
    div()
        .child(
            ui::panel_header(theme)
                .border_b_0()
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(t("ui-widgets-add"))
                .child(extra.len().to_string()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .p(px(m.spacing[2]))
                .gap(px(m.spacing[1]))
                .children(extra.into_iter().map(|id| {
                    let model = model.clone();
                    div().w(px(m.h44 * 2.)).flex().justify_start().child(
                        ui::button(widget_title(id), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                            .icon(Glyph::Plus)
                            .id(format!("widgets-add-{id}"))
                            .on_click(move |_, _, cx| {
                                model.update(cx, |s, cx| {
                                    s.edit(cx, |items| {
                                        items.push(MonitorWidget {
                                            id: id.into(),
                                            style: WidgetStyle::Value,
                                        })
                                    })
                                })
                            })
                            .build(theme),
                    )
                })),
        )
}
