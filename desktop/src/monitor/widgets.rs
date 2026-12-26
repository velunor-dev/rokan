//! Mirrors RokanViews/Monitor/WidgetReading.swift, LiveMonitor and ProcessSummary.
//! Unbounded meters are relative to the observed peak, including metrics without core history.
use super::*;
use WidgetStyle::*;
use display::{shown, usage};
use gpui_kit::{PathBuilder, canvas, point, relative};
use grid::Chart;
use rokan_app::{format, i18n::label_count};
use std::collections::HashMap;

pub struct Live<'a> {
    pub root: &'a Store,
    pub model: &'a store::MonitorStore,
    pub host: &'a HostMonitor,
    pub plots: &'a HashMap<String, Chart>,
    pub animate: bool,
    pub has_swap: bool,
    pub cores: bool,
    pub cx: &'a App,
}

fn ring(name: &str, text: &str, fraction: Option<f64>, level: MonitorLevel, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let stroke = px(m.spacing[1]);
    let ink = theme.color(display::ink(level));
    let track = theme.color(Track);
    let circle = canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let c = b.center();
            let r = b.size.width / 2.;
            for (f, color) in [(1., track), (fraction.unwrap_or_default().clamp(0., 1.) as f32, ink)] {
                if f == 0. {
                    continue;
                }
                let mut path = PathBuilder::stroke(stroke);
                path.move_to(point(c.x, c.y - r));
                for step in [0.5, 1.] {
                    let angle = f * std::f32::consts::TAU * step;
                    path.arc_to(point(r, r), px(0.), false, true, point(c.x + r * angle.sin(), c.y - r * angle.cos()));
                }
                if let Ok(p) = path.build() {
                    w.paint_path(p, color)
                }
            }
        },
    )
    .absolute()
    .size(px(m.h56));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(m.spacing[1]))
        .py(px(m.spacing[2]))
        .text_size(px(m.caption))
        .child(
            div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(m.h56))
                .child(circle)
                .child(div().truncate().child(shown(text).to_owned())),
        )
        .child(div().truncate().child(name.to_owned()))
}

fn ring_label(fraction: f64) -> String {
    format::percent((1000. * fraction).round() as u16)
}

fn figure(style: WidgetStyle, name: &str, text: &str, fraction: Option<f64>, level: MonitorLevel, percent: bool, theme: &Theme) -> Div {
    if style == Ring {
        let label = fraction.filter(|_| percent).map(ring_label);
        return ring(name, label.as_deref().unwrap_or(text), fraction, level, theme);
    }
    let n = fraction.filter(|_| style == Bar).map(|f| (1000. * f.clamp(0., 1.)).round() as u16);
    usage(name, text, n, level, false, theme)
}

pub fn rate_row(r: &MonitorRate, theme: &Theme) -> Div {
    usage(
        &r.name,
        &format!("{}   {}", r.first_text, r.second_text),
        None,
        MonitorLevel::Normal,
        false,
        theme,
    )
}

fn disk_key(path: &str) -> String {
    format!("disk:{path}")
}

pub fn plot_keys(id: &str, style: WidgetStyle, h: &HostMonitor) -> Vec<(String, bool)> {
    let line = id == "gpu" || style == Line;
    match id {
        "containers" | "targets" => vec![],
        "disk" => h.filesystems.iter().map(|d| (disk_key(&d.path), line)).collect(),
        _ => vec![(id.to_owned(), line)],
    }
}

pub fn rates(h: &HostMonitor, net: bool) -> [(&'static str, &str); 2] {
    if net {
        [("ui-monitor-down", &h.text.rx), ("ui-monitor-up", &h.text.tx)]
    } else {
        [("ui-monitor-read", &h.text.read), ("ui-monitor-write", &h.text.written)]
    }
}

impl Live<'_> {
    pub fn reading(&mut self, id: &str, style: WidgetStyle) -> Div {
        let theme = self.root.theme();
        let h = self.host;
        let u = &h.usage;
        let model = self.model;
        let name = widget_title(id);
        let editing = model.editing;
        let mut body = div();
        if id == "containers" {
            return containers(h, false, theme);
        }
        let animate = self.animate;
        if id == "disk" {
            if h.filesystems.is_empty() {
                return body.child("—");
            }
            for group in h.filesystems.chunks(if style == Ring { 2 } else { 1 }) {
                let mut row = div().when(style == Ring, |e| e.flex());
                for d in group {
                    let plot = &self.plots[&disk_key(&d.path)];
                    let f = d.permille.map(|n| n as f64 / 1000.);
                    plot.plot().sample(h.at, f.map(|v| v * 100.), None);
                    let help = format!(
                        "{}  {} · {} · {} {}",
                        d.display_name,
                        d.share_text,
                        d.percent_text,
                        t("ui-monitor-available"),
                        d.available_text
                    );
                    let value = if style == Line {
                        div()
                            .child(plot.draw(56., theme, animate))
                            .child(usage(&d.display_name, &d.share_text, None, d.level, false, theme))
                    } else {
                        figure(style, &d.display_name, &d.share_text, f, d.level, true, theme)
                    };
                    row = row.child(
                        div()
                            .when(style == Ring, |e| e.flex_1())
                            .child(ui::tooltip(format!("fs-{}", d.path), help, value, theme)),
                    );
                }
                body = body.child(row)
            }
            return body;
        }
        let plot = &self.plots[id];
        if matches!(id, "cpu" | "memory" | "gpu" | "network" | "swap" | "load" | "io") {
            plot.plot().history(id, model)
        }
        if id == "gpu" {
            return body.child(plot.draw(56., theme, animate)).children(h.gpus.iter().map(|g| {
                let text = if g.vram_text.is_empty() {
                    g.busy_text.clone()
                } else {
                    format!("{} · {}", g.busy_text, g.vram_text)
                };
                usage(&g.name, &text, g.busy, g.level, false, theme)
            }));
        }
        if matches!(id, "network" | "io") {
            let net = id == "network";
            if style != Line {
                let peak = plot.plot().peak();
                let values = if net { [h.rx, h.tx] } else { [h.read, h.written] };
                let parts = rates(h, net).into_iter().zip(values).map(|((key, text), n)| {
                    figure(
                        style,
                        &t(key),
                        text,
                        n.map(|n| if peak > 0. { n as f64 / peak } else { 0. }),
                        MonitorLevel::Normal,
                        false,
                        theme,
                    )
                });
                return body.child(ui::tooltip(
                    "relative",
                    t("ui-widgets-rate"),
                    div().when(style == Ring, |e| e.flex()).children(parts),
                    theme,
                ));
            }
            body = body.child(plot.draw(if editing { 56. } else { 88. }, theme, animate));
            if editing {
                return body;
            }
            if !net && h.disks.len() > 1 {
                body = body.children(h.disks.iter().map(|r| rate_row(r, theme)))
            }
            return body;
        }
        let (text, n, reported, percent) = match id {
            "cpu" => (h.text.cpu.clone(), u.cpu.map(f64::from), u.cpu_reading_level, true),
            "memory" => (
                if style == Bar && !editing {
                    u.memory_text.clone()
                } else {
                    h.text.memory.clone()
                },
                u.memory.map(f64::from),
                u.memory_reading_level,
                true,
            ),
            "swap" => (h.text.swap.clone(), h.swap.map(f64::from), h.swap_level, true),
            "load" => (
                if style == Ring { u.load_text.clone() } else { h.text.load.clone() },
                h.load.first().map(|&v| v as f64 / 100.),
                MonitorLevel::Normal,
                false,
            ),
            "latency" => (u.latency_text.clone(), u.latency.map(f64::from), MonitorLevel::Normal, false),
            "processes" => {
                let p = &self.root.features.processes.read(self.cx).snapshot;
                let n = (p.connection.as_ref() == Some(&u.connection)).then_some(p.total);
                (n.map_or_else(String::new, |n| n.to_string()), n.map(f64::from), MonitorLevel::Normal, false)
            }
            "forwards" => {
                let count = self
                    .root
                    .features
                    .forwards
                    .read(self.cx)
                    .snapshot
                    .running_rows
                    .iter()
                    .filter(|r| r.connection == u.connection)
                    .count();
                (count.to_string(), Some(count as f64), MonitorLevel::Normal, false)
            }
            _ => unreachable!(),
        };
        if matches!(id, "latency" | "processes" | "forwards") {
            plot.plot().sample(h.at, n, Some(if id == "latency" { grid::delay } else { grid::plain }))
        }
        if matches!(id, "load" | "latency") && n.is_none() {
            return body.child(usage(&name, &missing_widget(id), None, MonitorLevel::Normal, false, theme));
        }
        if style == Line {
            let headed = matches!(id, "cpu" | "latency") && !editing;
            body = body.child(plot.draw(if headed { 96. } else { 56. }, theme, animate));
            if !editing && !headed {
                body = body.child(usage(&name, &text, None, reported, false, theme))
            }
        } else {
            let peak = if percent { 1000. } else { plot.plot().peak() };
            let f = n.map(|v| if peak > 0. { v / peak } else { 0. });
            body = body
                .when(style == Ring, |e| e.flex())
                .child(figure(style, &name, &text, f, reported, percent, theme));
            if id == "memory" && !self.has_swap && !h.text.swap.is_empty() && (style == Ring || style == Bar && !editing) {
                let swap = figure(
                    style,
                    &widget_title("swap"),
                    &h.text.swap,
                    h.swap.map(|n| n as f64 / 1000.),
                    h.swap_level,
                    true,
                    theme,
                );
                body = body.child(ui::tooltip("swap-tip", t("ui-tip-swap"), swap, theme).when(style == Ring, |e| e.flex_1().min_w_0()))
            }
        }
        if id == "cpu" && self.cores && !editing {
            body = div()
                .child(body)
                .child(div().p(px(theme.metrics.spacing[2])).children(h.cores.chunks(2).map(|pair| {
                    div().flex().gap(px(theme.metrics.spacing[3])).children(pair.iter().map(|core| {
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(theme.metrics.spacing[1]))
                            .text_size(px(theme.metrics.caption))
                            .child(label_count("ui-monitor-core".into(), core.id))
                            .child(
                                div()
                                    .flex_1()
                                    .child(ui::meter::bar(core.permille as f64 / 1000., MonitorLevel::Normal, false, theme)),
                            )
                            .child(core.percent_text.clone())
                    }))
                })))
        }
        body.font_features(ui::numeric())
    }
}

pub(crate) fn containers(h: &HostMonitor, show_uptime: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .when(h.containers.is_empty(), |e| e.child("—"))
        .children(h.containers.iter().enumerate().map(|(i, c)| {
            let id = c.id.clone();
            let connection = h.usage.connection.clone();
            ui::control(("monitor-container", i), c.name.clone(), theme)
                .w_full()
                .h(px(m.h28))
                .px(px(m.spacing[2]))
                .gap(px(m.spacing[1]))
                .child(ui::status_dot("status", if c.running { ui::Status::Ok } else { ui::Status::Offline }, theme))
                .child(div().flex_1().truncate().child(c.name.clone()))
                .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(if show_uptime {
                    c.standing.clone()
                } else {
                    c.load.clone()
                }))
                .on_click(move |_, w, cx| {
                    w.dispatch_action(
                        Box::new(crate::shortcuts::ShowContainer {
                            connection: connection.clone(),
                            id: id.clone(),
                        }),
                        cx,
                    )
                })
        }))
}

pub fn process_usage(value: &str, permille: Option<u32>, width: f32, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .font_features(ui::numeric())
        .relative()
        .flex()
        .items_center()
        .justify_end()
        .w(px(width * m.scale))
        .h(px(m.h20))
        .px(px(m.spacing[0]))
        .when_some(permille, |e, n| {
            let ink = match process_level(n) {
                MonitorLevel::Normal => Data,
                MonitorLevel::High => StatusWarn,
                MonitorLevel::Alert => StatusAlert,
            };
            e.child(
                div()
                    .absolute()
                    .left_0()
                    .h_full()
                    .w(relative((n as f32 / 1000.).min(1.)))
                    .rounded(px(m.radius_bar))
                    .bg(theme.color(ink).opacity(0.24)),
            )
        })
        .child(value.to_owned())
}

pub fn processes(rows: &[rokan_app::processes::ProcessRow], theme: &Theme) -> Div {
    let m = &theme.metrics;
    let row = |name: &str, cpu: &str, memory: &str, cpu_n, mem_n| {
        div()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .h(px(22. * m.scale))
            .child(div().flex_1().min_w_0().truncate().child(name.to_owned()))
            .child(process_usage(cpu, cpu_n, 64., theme))
            .child(process_usage(memory, mem_n, 72., theme))
    };
    div()
        .px(px(m.spacing[3]))
        .text_size(px(m.caption))
        .child(
            row(
                &t("processes-column-name"),
                &t("processes-column-cpu"),
                &t("processes-column-memory"),
                None,
                None,
            )
            .text_color(theme.color(TextTertiary)),
        )
        .children(
            rows.iter()
                .map(|v| row(&v.name, &v.cpu, &v.memory, v.cpu_permille, v.memory_permille.map(u32::from))),
        )
}

#[test]
fn ring_label_rounds_like_the_panel() {
    for (permille, text) in [(145, "15%"), (345, "35%"), (995, "100%")] {
        assert_eq!(ring_label(f64::from(permille) / 1000.), text);
    }
}
