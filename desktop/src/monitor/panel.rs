//! Mirrors RokanViews/Monitor/MonitorPanel.swift. The dock uses a compact range menu at its default width; the wider
//! dock shows the ranges as segments that stay still, since the native range is a menu, not a SegControl.
use super::*;
use crate::latency::{chart::Chart, section::Section, widget::Source};
use display::State;
use rokan_app::layout::{DetailSection, LayoutEdit};
use std::collections::HashMap;
use widget_editor as editor;

pub fn panel(id: &'static str, root: Entity<Store>, cx: &mut App) -> PanelDef {
    if id == "system" {
        return PanelDef::new(id, Dock::Trailing, "hosts-column-os", cx.new(|cx| system::System::new(root, cx)).into());
    }
    let accessory = cx.new(|_| Accessory(root.clone()));
    let view = cx.new(|cx| {
        cx.observe(&root, |panel: &mut MonitorPanel, root, cx| {
            if root.read(cx).boot().lock.locked {
                panel.plots.clear();
                panel.connection = None;
                panel.error = None;
                panel.targets.update(cx, |s, cx| s.refresh(cx));
                panel.source.update(cx, |s, cx| s.refresh(cx));
                root.read(cx).features.monitor.clone().update(cx, |m, _| {
                    m.editing = false;
                    m.expanded.clear();
                    m.error = None;
                });
            }
        })
        .detach();
        cx.subscribe(&root, |panel: &mut MonitorPanel, _, _: &crate::bridge::SettingsChanged, cx| {
            panel.plots.values().for_each(|chart| chart.plot().relabel());
            cx.notify()
        })
        .detach();
        let scroll = gpui_kit::ScrollHandle::new();
        let targets = cx.new(|cx| Section::new(root.clone(), scroll.clone(), cx));
        let source = cx.new(|cx| Source::new(root.clone(), cx));
        MonitorPanel {
            #[cfg(test)]
            draws: 0,
            root,
            targets,
            source,
            scroll,
            plots: HashMap::new(),
            process_rows: 0,
            cores: false,
            others: false,
            connection: None,
            error: None,
        }
    });
    PanelDef {
        accessory: Some(accessory.into()),
        ..PanelDef::new(id, Dock::Trailing, "ui-panel-monitor", view.into())
    }
}

struct Accessory(Entity<Store>);
impl Render for Accessory {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.0.read(cx);
        let model = s.features.monitor.clone();
        let monitor = s.core().monitor();
        let theme = s.theme();
        let m = &theme.metrics;
        let tiers = [
            (MonitorTier::Live, "ui-monitor-range-live"),
            (MonitorTier::Hour, "ui-monitor-range-hour"),
            (MonitorTier::Day, "ui-monitor-range-day"),
        ];
        let selected = model.read(cx).tier as usize;
        let wide = s
            .core()
            .settings()
            .layout("terminal".into())
            .and_then(|l| l.trailing.size)
            .is_some_and(|v| v as f32 * m.scale >= m.h44 * 10.);
        let mut bar = div().flex().items_center().gap(px(m.spacing[1]));
        if !wide {
            let items = tiers.map(|(tier, key)| {
                let monitor = monitor.clone();
                ui::MenuItem::choice(t(key), tier as usize == selected, move |_, _| monitor.set_tier(MonitorSlot::Dock, tier))
            });
            let trigger = ui::control("monitor-range", t("ui-monitor-range"), theme)
                .h(px(m.h24))
                .gap(px(m.spacing[1]))
                .text_size(px(m.caption))
                .child(t(tiers[selected].1))
                .child(icon(Glyph::CaretDown, px(m.icon_small), theme.color(Icon)));
            bar = bar.child(ui::menu(items.into()).selected(selected).build("monitor-range-menu", trigger, theme))
        }
        let edit = ui::MenuItem::new(t("ui-widgets-edit"), Glyph::PencilSimple, move |_, cx| {
            model.update(cx, |s, cx| {
                s.editing = true;
                cx.notify()
            })
        });
        let trigger = ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
            .id("monitor-more")
            .look(ui::IconLook::Bare)
            .trigger(theme);
        let more = ui::menu(vec![edit]).build("monitor-actions", trigger, theme).into_any_element();
        if wide {
            bar = bar.child(
                ui::seg_control(
                    "monitor-range",
                    tiers.map(|(_, k)| ui::Choice::new(t(k))).into(),
                    selected,
                    ui::ControlSize::Compact,
                    self.0.read(cx).theme(),
                    move |i, _, _| monitor.set_tier(MonitorSlot::Dock, tiers[*i].0),
                )
                .sliding(false),
            )
        }
        bar.child(more)
    }
}

pub(crate) struct MonitorPanel {
    #[cfg(test)]
    pub(super) draws: u64,
    root: Entity<Store>,
    pub(crate) targets: Entity<Section>,
    pub(crate) source: Entity<Source>,
    pub(super) plots: HashMap<String, grid::Chart>,
    scroll: gpui_kit::ScrollHandle,
    connection: Option<String>,
    process_rows: usize,
    cores: bool,
    others: bool,
    error: Option<String>,
}

pub(super) fn sections(items: &[MonitorWidget], saved: &[DetailSection]) -> Vec<DetailSection> {
    let mut rows = monitor_sections(items);
    for row in &mut rows {
        if let Some(prev) = saved.iter().find(|v| v.id == row.id) {
            row.collapsed = prev.collapsed;
        }
    }
    rows
}

fn meta(id: &str, h: &HostMonitor, editing: bool, s: &Store, cx: &App) -> String {
    match id {
        "cpu" => display::shown(&h.text.cpu).into(),
        "memory" => display::shown(&h.text.memory).into(),
        "latency" => h.usage.latency_text.clone(),
        "disk" if !h.filesystems.is_empty() => h.filesystems.len().to_string(),
        "gpu" => h.gpu_meta.clone(),
        "processes" if !editing => {
            let p = s.features.processes.read(cx);
            p.sort_title().map_or_else(String::new, |title| format!("{title} · {}", p.snapshot.total))
        }
        _ => String::new(),
    }
}
fn style(items: &[MonitorWidget], id: &str) -> WidgetStyle {
    items.iter().find(|v| v.id == id).map_or(WidgetStyle::Value, |v| v.style)
}
fn item<'a>(h: &'a HostMonitor, id: &str) -> Option<&'a MonitorItem> {
    h.items.iter().find(|v| v.id == if id == "swap" { "memory" } else { id })
}
impl MonitorPanel {
    fn sync_charts(&mut self, items: &[MonitorWidget], cx: &mut Context<Self>) {
        let s = self.root.read(cx);
        let m = s.features.monitor.read(cx);
        let target = store::target(s, m);
        if self.connection.as_deref() != target {
            self.connection = target.map(str::to_owned);
            self.plots.clear();
            self.cores = false;
            self.others = false;
        }
        let Some(h) = &m.host else { return };
        let host = h.usage.connection.clone();
        let keys: Vec<(String, bool)> = monitor_sections(items)
            .iter()
            .flat_map(|row| widgets::plot_keys(&row.id, style(items, &row.id), h))
            .collect();
        self.targets.update(cx, |s, cx| s.follow(&host, cx));
        self.source.update(cx, |s, cx| s.follow(&host, cx));
        self.plots.retain(|key, _| keys.iter().any(|(k, _)| k == key));
        for (key, line) in keys {
            self.plots.entry(key).or_default().show(line, &self.root, cx);
        }
    }
    fn traced(&self, id: &str, cx: &App) -> Option<Entity<Chart>> {
        self.source.read(cx).chart().filter(|_| id == "latency")
    }
    fn enable(&mut self, local: bool, cx: &mut Context<Self>) {
        let core = self.root.read(cx).core().clone();
        cx.spawn(async move |weak, cx| {
            let result = if local {
                core.settings().set_monitor_local(true).await
            } else {
                core.monitor().set_enabled(true).await
            };
            let _ = weak.update(cx, |s, cx| {
                s.error = result.err().map(|e| e.to_string());
                cx.notify()
            });
        })
        .detach()
    }
    fn collapse(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        let s = self.root.read(cx);
        let defaults = monitor_sections(&s.features.monitor.read(cx).items());
        let write = s
            .core()
            .settings()
            .edit_layout("terminal".into(), vec![], LayoutEdit::CollapseDetail { defaults, id, on });
        cx.spawn(async move |weak, cx| {
            let error = write.wait().await.err().map(|e| e.to_string());
            let _ = weak.update(cx, |s, cx| {
                s.error = error;
                cx.notify()
            });
        })
        .detach()
    }
    fn heading(&self, id: &str, style: WidgetStyle, open: bool, h: &HostMonitor, cx: &Context<Self>) -> Div {
        let s = self.root.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let reading = item(h, id);
        let current = reading.is_none_or(|i| i.failed_at.is_none() && i.stale_seconds == 0);
        let mut name = widget_title(id);
        if id == "network"
            && let Some(net) = h.interfaces.first()
        {
            name.push_str(" · ");
            name.push_str(&net.name)
        }
        let key = id.to_owned();
        let help = match id {
            "swap" => Some("ui-tip-swap"),
            "load" => Some("ui-tip-load"),
            _ => None,
        };
        let title = div()
            .truncate()
            .font_weight(crate::ui::SEMIBOLD)
            .text_color(theme.color(TextEmphasis))
            .child(name.clone());
        let mut button = ui::disclosure(format!("monitor-{id}"), name, open)
            .build(theme)
            .debug_selector({
                let key = key.clone();
                move || format!("monitor-{key}")
            })
            .h(px(m.spacing[6]))
            .text_size(px(m.caption))
            .flex_1()
            .min_w_0()
            .gap(px(m.spacing[1]))
            .overflow_hidden()
            .child(match help {
                Some(help) => ui::tooltip("title-tip", t(help), title, theme).min_w_0().into_any_element(),
                None => title.into_any_element(),
            })
            .on_click(cx.listener(move |s, _, _, cx| s.collapse(key.clone(), open, cx)));
        let mut info = div()
            .flex()
            .flex_1()
            .items_center()
            .min_w_0()
            .gap(px(10. * m.scale))
            .text_color(theme.color(TextSecondary))
            .text_size(px(m.caption));
        if current {
            let value = match (id, self.targets.read(cx).shown.count) {
                ("targets", count) if count > 0 => count.to_string(),
                _ if self.traced(id, cx).is_some() => String::new(),
                _ => meta(id, h, false, s, cx),
            };
            if !value.is_empty() {
                info = info.child(heading_value(id, style, value, &h.usage, theme))
            }
            if id == "latency" {
                info = info.children(self.source.read(cx).values(theme))
            }
            if id == "cpu" {
                if h.benching {
                    info = info.child(ui::mark(t("ui-bench-running"), theme))
                }
                info = info.children(super::cells::load(h).map(|load| div().truncate().text_color(theme.color(TextTertiary)).child(format!("· {load}"))))
            }
            if id == "gpu" {
                let model = if h.gpus.len() == 1 {
                    h.gpus[0].name.clone()
                } else {
                    rokan_app::i18n::label_count("ui-monitor-gpu-count".into(), h.gpus.len() as u32)
                };
                info = info.child(div().truncate().text_color(theme.color(TextTertiary)).child(format!("· {model}")))
            }
            if matches!(id, "network" | "io") && style == WidgetStyle::Line {
                for ((key, text), ink) in widgets::rates(h, id == "network").into_iter().zip([ChartBlue, ChartTeal]) {
                    info = info.child(
                        div()
                            .flex()
                            .items_center()
                            .min_w_0()
                            .gap(px(5. * m.scale))
                            .child(div().flex_none().w(px(m.spacing[1])).h(px(m.accent_line)).bg(theme.color(ink)))
                            .child(div().truncate().child(format!("{} {}", t(key), display::shown(text)))),
                    )
                }
            }
        }
        if let Some(i) = reading {
            if i.failed_at.is_some() {
                info = info.child(icon(Glyph::WarningCircle, px(m.icon_small), theme.color(StatusWarn)))
            } else if let Some(age) = display::stale(id, i, theme) {
                info = info.child(age)
            } else if i.updating {
                info = info.child(ui::spinner(theme)).child(t("ui-monitor-updating"))
            }
        }
        button = button.child(info);
        let mut row = ui::panel_header(theme).h(px(m.spacing[6])).border_b_0().child(button);
        if id == "cpu" {
            row = row.child(
                ui::button(t("ui-monitor-cores"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                    .id("monitor-cores")
                    .on(self.cores)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.cores = !s.cores;
                        cx.notify()
                    }))
                    .build(theme),
            )
        }
        if id == "latency" {
            row = row.children(self.source.read(cx).menu(theme))
        }
        if id == "targets" && self.targets.read(cx).shown.count > 0 {
            row = row.child(self.targets.read(cx).add(theme))
        }
        row
    }
}
pub(super) fn heading_value(id: &str, style: WidgetStyle, value: String, u: &HostUsage, theme: &Theme) -> Div {
    let level = if id == "cpu" && style == WidgetStyle::Line {
        u.cpu_reading_level
    } else {
        MonitorLevel::Normal
    };
    div()
        .when(level != MonitorLevel::Normal, |e| e.text_color(theme.color(display::ink(level))))
        .child(value)
}
impl Render for MonitorPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        store::mount(&self.root, true, w, cx);
        let items = self.root.read(cx).features.monitor.read(cx).items();
        self.sync_charts(&items, cx);
        let s = self.root.read(cx);
        let model = &s.features.monitor;
        let m = model.read(cx);
        let target = store::target(s, m);
        let state = display::state(
            target,
            m.summary.enabled,
            target != Some(&m.local) || m.settings.monitor_local(),
            m.host.as_ref(),
        );
        let live = state == State::Live;
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .debug_selector(|| "monitor-panel".into())
            .when_some(self.error.as_ref().or(m.widgets.error.as_ref()), |e, msg| {
                e.child(ui::error_text("monitor-enable-error", msg.clone(), s.theme()))
            });
        let mut list = ui::scroll("monitor-scroll", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical)
            .handle(&self.scroll)
            .edge_fade(Panel, s.theme());
        let drag = editor::movable(model, s.theme());
        if m.editing {
            root = root.child(editor::header(model, s.theme()));
            for (index, item) in items.iter().enumerate() {
                let host = m.host.as_ref().filter(|_| live);
                let traced = self.traced(&item.id, cx).filter(|_| host.is_some());
                let value = host.map(|h| match traced {
                    Some(_) => div()
                        .flex()
                        .gap(px(10. * s.theme().metrics.scale))
                        .children(self.source.read(cx).values(s.theme())),
                    None => heading_value(&item.id, item.style, meta(&item.id, h, true, s, cx), &h.usage, s.theme()),
                });
                let item_drag = drag.item(item.id.clone());
                let heading = item_drag.handle(editor::heading(index, &items, value, traced.is_some(), model, s.theme()));
                let mut section = div().id(item.id.clone()).child(heading);
                if let Some(chart) = traced {
                    section = section.child(chart)
                } else if let Some(host) = host {
                    let mut view = widgets::Live {
                        root: s,
                        model: m,
                        host,
                        plots: &self.plots,
                        animate: ui::motion::enabled(w, cx),
                        has_swap: items.iter().any(|w| w.id == "swap"),
                        cores: false,
                        cx,
                    };
                    section = section.child(div().id(("preview", index)).child(view.reading(&item.id, item.style)))
                }
                list = list.child(item_drag.row(section));
            }
            return root.child(list.child(editor::extras(&items, model, s.theme())));
        }
        let controls = m
            .host
            .as_ref()
            .filter(|h| Some(h.usage.connection.as_str()) == target)
            .and_then(|h| h.agent.as_ref())
            .filter(|a| show_agent(state, a.state, a.failed))
            .map(|a| agent::controls(target.unwrap(), a, s, cx));
        if !live {
            let mut message = display::message(state, m.host.as_ref(), s, cx);
            if matches!(state, State::Off | State::LocalOff) {
                message = message.child(
                    ui::button(t("ui-monitor-enable"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                        .id("monitor-enable")
                        .on_click(cx.listener(move |s, _, _, cx| s.enable(state == State::LocalOff, cx)))
                        .build(s.theme()),
                )
            }
            return root.child(list.child(message)).children(controls);
        }
        let h = m.host.as_ref().unwrap();
        if !h.text.status.is_empty() {
            list = list.child(div().flex_none().p(px(s.theme().metrics.spacing[2])).child(h.text.status.clone()))
        }
        let stored = m.settings.layout("terminal".into()).map(|l| l.sections).unwrap_or_default();
        let p = s.features.processes.read(cx);
        let mut rows = sections(&items, &stored);
        let hidden = hidden_sections(
            h.usage.connection == m.local,
            !h.gpus.is_empty(),
            p.snapshot.connection.as_ref() == Some(&h.usage.connection),
            p.snapshot.status,
            !p.rows.is_empty(),
        );
        rows.retain(|row| !hidden.contains(&row.id));
        list = list.flex().flex_col();
        let last = rows.iter().rposition(|row| !row.collapsed);
        let motion = s.theme().motion;
        let has_swap = items.iter().any(|v| v.id == "swap");
        for (index, section) in rows.into_iter().enumerate() {
            let id = &section.id;
            let open = !section.collapsed;
            let progress = ui::motion::expansion(format!("open-{id}"), open, motion, w, cx);
            let s = self.root.read(cx);
            let m = s.features.monitor.read(cx);
            let theme = s.theme();
            let h = m.host.as_ref().unwrap();
            let style = style(&items, id);
            let movable = (!matches!(id.as_str(), "containers" | "gpu" | "targets")).then(|| drag.item(id.clone()));
            let heading = self
                .heading(id, style, open, h, cx)
                .flex_none()
                .when_some(movable.as_ref(), |row, item| item.handle(row));
            let section = div().id(id.clone()).flex().flex_col().child(heading);
            let attach = |section: gpui_kit::Stateful<Div>| match movable {
                Some(item) => item.row(section).into_any_element(),
                None => section.into_any_element(),
            };
            if !progress.shown() {
                list = list.child(attach(section.flex_none()));
                continue;
            }
            let fill = id == "processes" && style == WidgetStyle::Value && last == Some(index);
            let traced = self.traced(id, cx);
            let reading = item(h, id).filter(|_| traced.is_none());
            let failed = reading.filter(|i| i.failed_at.is_some());
            let stale = reading.is_some_and(|i| i.stale_seconds > 0);
            let mut body = div()
                .opacity(progress.progress)
                .overflow_hidden()
                .children(failed.map(|i| display::failure(h, i, s, cx)));
            if failed.is_none() || id == "disk" && !h.filesystems.is_empty() {
                let mut view = widgets::Live {
                    root: s,
                    model: m,
                    host: h,
                    plots: &self.plots,
                    animate: ui::motion::enabled(w, cx) && !stale,
                    has_swap,
                    cores: self.cores,
                    cx,
                };
                let content = if id == "processes" && style == WidgetStyle::Value {
                    let rows = &s.features.processes.read(cx).rows;
                    let limit = if fill { self.process_rows } else { 6 };
                    widgets::processes(&rows[..rows.len().min(limit)], theme).debug_selector(|| "monitor-process-list".into())
                } else if id == "targets" {
                    div().child(self.targets.clone())
                } else if let Some(chart) = traced {
                    div().child(chart)
                } else {
                    view.reading(id, style)
                };
                body = body.child(content.when(stale || failed.is_some(), |e| e.opacity(0.55)));
                if style == WidgetStyle::Line
                    && let Some(i) = reading.filter(|_| stale)
                {
                    body = body.child(
                        div()
                            .text_size(px(theme.metrics.caption))
                            .text_color(theme.color(TextSecondary))
                            .child(stale_reading(i.stale_seconds).stopped),
                    );
                }
                if id == "network" && style == WidgetStyle::Line && (h.interfaces.len() > 1 || !h.virtual_interfaces.is_empty()) {
                    let metrics = &theme.metrics;
                    let other = h.interfaces.iter().skip(1).chain(&h.virtual_interfaces);
                    let count = rokan_app::i18n::label_count(
                        "ui-monitor-interface-count".into(),
                        (h.interfaces.len().saturating_sub(1) + h.virtual_interfaces.len()) as u32,
                    );
                    let names = other.clone().map(|r| r.name.as_str()).collect::<Vec<_>>().join(" · ");
                    let label = t("ui-monitor-other-interfaces");
                    let toggle = ui::disclosure("monitor-other-interfaces", format!("{label} {names} {count}"), self.others)
                        .caret(metrics.spacing[2], TextTertiary)
                        .build(theme)
                        .w_full()
                        .h(px(metrics.h24))
                        .px(px(metrics.spacing[2]))
                        .gap(px(metrics.spacing[1]))
                        .text_size(px(metrics.caption))
                        .text_color(theme.color(TextTertiary))
                        .child(div().flex_none().child(label))
                        .child(
                            div()
                                .debug_selector(|| "monitor-interface-names".into())
                                .flex_1()
                                .min_w_0()
                                .text_right()
                                .truncate()
                                .child(names),
                        )
                        .child(div().flex_none().child(count))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.others = !s.others;
                            cx.notify()
                        }));
                    body = body.child(toggle);
                    if self.others {
                        body = body.children(other.map(|r| widgets::rate_row(r, theme)))
                    }
                }
            }
            let height = match id.as_str() {
                "containers" => h.containers.len().max(1) as f32 * theme.metrics.h28,
                "gpu" => theme.metrics.h56 + theme.metrics.h24 * h.gpus.len() as f32,
                "targets" => self.targets.read(cx).height(theme),
                _ => theme.metrics.h56,
            };
            let fill = fill && progress.full_height();
            if fill {
                body = body.h_full().debug_selector(|| "monitor-process-space".into());
            }
            let body = progress.clip(("body", index), body, height);
            let row = div().overflow_hidden();
            let row = if fill {
                let old = self.process_rows;
                let weak = cx.weak_entity();
                let height = 22. * theme.metrics.scale;
                row.flex_1().min_h(px(theme.metrics.h44)).on_children_prepainted(move |bounds, _, cx| {
                    let count = ((f32::from(bounds[0].size.height) / height) as usize).saturating_sub(1);
                    if count != old {
                        let weak = weak.clone();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |panel, cx| {
                                panel.process_rows = count;
                                cx.notify()
                            });
                        });
                    }
                })
            } else {
                row.flex_none()
            };
            let section = if fill {
                section.flex_1().min_h(px(theme.metrics.spacing[6] + theme.metrics.h44))
            } else {
                section.flex_none()
            };
            list = list.child(attach(section.child(row.id(format!("body-{id}")).child(body))))
        }
        root.child(list).children(controls)
    }
}
