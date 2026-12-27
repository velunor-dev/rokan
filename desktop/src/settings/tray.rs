//! Mirrors MenuBarSection.swift. Load the full catalog only on entry or a catalog
//! revision. Serialize list and metric edits since they replace ordered collections.
use super::*;
use crate::tray::pins::{metric, preview, status};
use rokan_app::{
    hosts::HostAction,
    pins::{PinMetric, PinStyle, Pins},
};

pub(super) const SECTION: Section = Section {
    id: "settings-tray",
    title: "ui-settings-tray",
    view: SettingsView::tray,
};
#[derive(Default)]
pub(super) struct Catalog {
    revision: Option<u64>,
    rows: Vec<rokan_app::forwards::HostChoice>,
    error: Option<String>,
}

impl SettingsView {
    fn load_pins(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let rev = store.hosts().revision;
        if self.catalog.revision == Some(rev) || store.hosts().loading {
            return;
        }
        self.catalog = Catalog {
            revision: Some(rev),
            ..Default::default()
        };
        let core = store.core().clone();
        let guard = crate::lock::Guard::new(store);
        cx.spawn(async move |weak, cx| {
            let choices = core.forwards().host_choices().await;
            guard.apply(&weak, cx, |s, cx| {
                if s.catalog.revision != Some(rev) {
                    return;
                }
                match choices {
                    Ok(mut rows) => {
                        let hosts = core.hosts();
                        rows.retain(|r| hosts.menu(vec![r.id.clone()]).iter().any(|i| i.action == HostAction::PinToMenuBar && i.enabled));
                        s.catalog.rows = rows;
                    }
                    Err(e) => s.catalog.error = Some(e.to_string()),
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn pin_edit(&mut self, cx: &mut Context<Self>, change: impl AsyncFnOnce(Arc<Pins>) -> Result<(), AppError> + 'static) {
        let core = self.store.read(cx).core().clone();
        let entry = self.picks.entry("ui-pin-add").or_default();
        if entry.pending.is_some() || core.state().lock.locked {
            return;
        }
        entry.pending = Some(Box::new(()));
        entry.error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let error = change(core.pins()).await.err().map(|e| e.to_string());
            let _ = weak.update(cx, |s, cx| {
                s.picks.insert("ui-pin-add", PickStatus { pending: None, error });
                cx.notify()
            });
        })
        .detach();
    }
    fn reorder_metric(&mut self, metric: PinMetric, to: usize, cx: &mut Context<Self>) {
        let mut order = self.store.read(cx).core().pins().state().metric_order;
        if order.get(to) == Some(&metric) {
            return;
        }
        order.retain(|m| *m != metric);
        order.insert(to, metric);
        self.pin_edit(cx, async move |pins| pins.set_metric_order(order).await)
    }
    fn tray(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        self.load_pins(cx);
        let pins = self.store.read(cx).core().pins().state();
        let styles = [PinStyle::Bars, PinStyle::Rings, PinStyle::Number];
        let style = self.segments(
            "ui-pin-style",
            ["ui-pin-bars", "ui-pin-rings", "ui-pin-number"].map(t).into(),
            pins.style as usize,
            cx,
            move |s, i, cx| s.pin_edit(cx, async move |pins| pins.set_style(styles[i]).await),
        );
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let busy = self.pending::<()>("ui-pin-add").is_some();
        let full = pins.rows.len() >= pins.limit as usize;
        let mut servers = Vec::new();
        for (i, r) in pins.rows.iter().enumerate() {
            let mut line = div().flex().items_center().px(px(m.spacing[3])).min_h(px(m.h56)).gap(px(m.spacing[1])).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(r.name.clone()))
                    .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(t(status(r.state)))),
            );
            for (key, glyph, to) in [
                ("ui-move-up", Glyph::CaretUp, i.checked_sub(1)),
                ("ui-move-down", Glyph::CaretDown, (i + 1 < pins.rows.len()).then_some(i + 1)),
                ("ui-pin-unpin", Glyph::X, None),
            ] {
                let id = r.connection.clone();
                if to.is_none() && glyph != Glyph::X {
                    line = line.child(div().w(px(m.h24)));
                    continue;
                }
                line = line.child(self.icon_action((key, i).into(), t(key), glyph, busy, cx, move |s, _, _, cx| {
                    let id = id.clone();
                    s.pin_edit(cx, async move |pins| match to {
                        Some(to) => pins.move_pin(id, to as u32).await,
                        None => pins.unpin(id).await,
                    })
                }));
            }
            servers.push(line)
        }
        let mut choices = vec![ui::Choice::new(t("ui-pin-add-placeholder")).disabled(true)];
        let mut ids = Vec::new();
        if !full && !busy {
            for r in &self.catalog.rows {
                choices.push(ui::Choice::new(r.name.clone()));
                ids.push(r.id.clone());
            }
        }
        let add = ui::dropdown(
            t("ui-pin-add"),
            choices,
            0,
            theme,
            cx.listener(move |s, i: &usize, _, cx| {
                let id = ids[*i - 1].clone();
                s.pin_edit(cx, async move |pins| pins.pin(id).await)
            }),
        );
        servers.push(self.row(
            "ui-pin-add",
            self.catalog.error.clone().or_else(|| full.then(|| t("ui-pin-limit-hint"))),
            add,
            cx,
        ));
        let mut rows = vec![
            self.row(
                "ui-pin-preview",
                Some(t("ui-pin-preview-hint")),
                preview(store, &pins, pins.style, 2, w, cx),
                cx,
            ),
            self.row("ui-pin-style", None, style, cx),
        ];
        let drag = ui::DragList::new(
            "metrics",
            gpui_kit::Axis::Vertical,
            theme,
            cx.listener(move |s, &((key, _), (_, to)), _, cx| {
                if !busy {
                    s.reorder_metric(key, to, cx)
                }
            }),
        );
        for (i, &key) in pins.metric_order.iter().enumerate() {
            let label = metric(key);
            let on = pins.metrics.contains(&key);
            let last = on && pins.metrics.len() == 1;
            let change = cx.listener(move |s, on: &bool, _, cx| {
                let mut metrics = s.store.read(cx).core().pins().state().metrics;
                metrics.retain(|m| *m != key);
                if *on {
                    metrics.push(key)
                }
                s.pin_edit(cx, async move |pins| pins.set_metrics(metrics).await)
            });
            let toggle = ui::toggle(t(label), on, crate::tray::state(last || busy), theme).on_change(move |v, _, w, cx| change(&v, w, cx));
            let position = HashMap::from([("name".into(), t(label)), ("n".into(), (i + 1).to_string())]);
            let item = drag.item((key, i));
            let grip = ui::control(("pin-grip", key as usize), label_args("ui-pin-position".into(), position), theme)
                .aria_keyshortcuts("Alt+ArrowUp Alt+ArrowDown")
                .w(px(m.spacing[3]))
                .h(px(m.h32))
                .child(ui::drag_grip(theme))
                .when(!busy, |e| item.handle(e));
            rows.push(
                div().child(
                    item.row(
                        self.anchored(label)
                            .flex()
                            .items_center()
                            .min_h(px(m.h40))
                            .px(px(m.spacing[3]))
                            .gap(px(m.spacing[2]))
                            .child(grip)
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(ui::MEDIUM)
                                    .text_color(theme.color(if on { TextEmphasis } else { TextTertiary }))
                                    .child(t(label)),
                            )
                            .child(toggle),
                    ),
                ),
            );
        }
        let key = "ui-pin-hide-when-locked";
        let toggle = self.toggle(key, pins.hide_when_locked, cx, move |s, on, cx| {
            let pins = s.store.read(cx).core().pins();
            s.pick(key, on, cx, async move |_, on| pins.set_hide_when_locked(on).await)
        });
        rows.push(self.row(key, None, toggle, cx));
        let groups = self
            .groups(cx)
            .child(self.group_with_hint("ui-pin-servers", format!("{} / {}", pins.rows.len(), pins.limit), servers, w, cx));
        if cfg!(target_os = "linux") {
            return groups; // hosts are lines of the system menu there and have no icons
        }
        groups.child(self.group_with_hint("ui-settings-appearance", t("ui-pin-metrics-hint"), rows, w, cx))
    }
}
