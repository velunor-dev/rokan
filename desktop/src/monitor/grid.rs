//! Mirrors RokanViews/Monitor/Chart.swift. Pan one sample width under a fixed grid.
//! Only advancing sample times start a finite slide. Inactive windows step on arrivals.
//! The panel keeps the plot data and a `Chart` drawn as a line draws it in its own view, so a slide
//! step re-renders that view alone. The view observes the monitor store, so it is rebuilt in the
//! frame the panel updates the data. It is a plain view, not `.cached`: a cached view inside a
//! composited scroll layer is not prepainted, the window stops tracking it, and its next slide step
//! wakes nothing.
//! `begin` goes by the first point in the window, as Chart.swift does. After a gap, there is nothing to its left, so the
//! line begins at zero one sample before the first reading; with no point at all it is zero up to the end. Without a gap
//! only the older samples are gone, and the line has no beginning.
use super::*;
use gpui_kit::{Animation, AnimationExt as _, Bounds, Pixels, relative};
use std::{
    cell::{Cell, RefCell, RefMut},
    rc::Rc,
    time::Duration,
};
use ui::chart::Series;

const SAMPLE: i64 = 1000;
type Points = Vec<(i64, Option<f64>, bool)>;
type Axis = fn(f64) -> (f64, Vec<String>);

pub fn plain(peak: f64) -> (f64, Vec<String>) {
    (peak, axis_ticks(peak))
}

pub fn delay(peak: f64) -> (f64, Vec<String>) {
    let axis = rokan_app::latency::latency_axis(peak as u32);
    (axis.top.into(), axis.ticks)
}

#[derive(Default)]
pub struct Plot {
    lines: Vec<Series>,
    end: u64,
    source: (Option<u64>, bool),
    tier: MonitorTier,
    span: u64,
    top: f64,
    axis: Option<Axis>,
    pub(super) ticks: Vec<String>,
    slide: u64,
    shown: Rc<Cell<Option<Bounds<Pixels>>>>,
    height: f32,
    animate: bool,
}

#[derive(Default)]
pub struct Chart {
    plot: Rc<RefCell<Plot>>,
    view: Option<Entity<ChartView>>,
}

pub struct ChartView {
    #[cfg(test)]
    pub(super) draws: u64,
    plot: Rc<RefCell<Plot>>,
    root: Entity<Store>,
}

impl Chart {
    pub fn show(&mut self, line: bool, root: &Entity<Store>, cx: &mut App) {
        if !line {
            self.view = None;
        } else if self.view.is_none() {
            let (plot, root) = (self.plot.clone(), root.clone());
            let monitor = root.read(cx).features.monitor.clone();
            self.view = Some(cx.new(|cx| {
                cx.observe(&monitor, |_, _, cx| cx.notify()).detach();
                ChartView {
                    #[cfg(test)]
                    draws: 0,
                    plot,
                    root,
                }
            }));
        }
    }

    #[cfg(test)]
    pub(super) fn view(&self) -> Entity<ChartView> {
        self.view.clone().unwrap()
    }

    pub fn plot(&self) -> RefMut<'_, Plot> {
        self.plot.borrow_mut()
    }

    pub fn draw(&self, height: f32, theme: &Theme, animate: bool) -> AnyElement {
        let mut plot = self.plot.borrow_mut();
        (plot.height, plot.animate) = (height, animate);
        match &self.view {
            Some(view) => view.clone().into_any_element(),
            None => plot.draw(height, theme, animate).into_any_element(),
        }
    }
}

impl Render for ChartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        let mut plot = self.plot.borrow_mut();
        let (height, animate) = (plot.height, plot.animate);
        plot.draw(height, self.root.read(cx).theme(), animate)
    }
}

pub fn span(tier: MonitorTier) -> u64 {
    match tier {
        MonitorTier::Live => u64::from(monitor_live_seconds()) * 1000,
        MonitorTier::Hour => 3_600_000,
        MonitorTier::Day => 86_400_000,
    }
}

fn value(p: &MonitorPoint, key: &str, peak: bool) -> Option<f64> {
    Some(match key {
        "cpu" => f64::from(if peak { p.cpu_max } else { p.cpu }?) / 10.,
        "memory" => f64::from(if peak { p.memory_max } else { p.memory }?) / 10.,
        "swap" => f64::from(if peak { p.swap_max } else { p.swap }?) / 10.,
        "load" => f64::from(if peak { p.load_max } else { p.load }?) / 100.,
        "gpu" => f64::from(p.gpu?) / 10.,
        "network" => if peak { p.rx_max } else { p.rx }? as f64,
        "tx" => if peak { p.tx_max } else { p.tx }? as f64,
        "io" => if peak { p.read_max } else { p.read }? as f64,
        "written" => if peak { p.written_max } else { p.written }? as f64,
        _ => return None,
    })
}
fn begin(points: &mut Points, end: u64, span: u64, step: i64) -> Option<i64> {
    let end = end as i64;
    let shown = points.iter().position(|p| p.0 >= end - span as i64).unwrap_or(points.len());
    if points.get(shown).is_some_and(|p| !p.2) {
        return None;
    }
    let Some(first) = points[shown..].iter().position(|p| p.1.is_some()).map(|i| shown + i) else {
        points.clear();
        return Some(end);
    };
    let zero = if points[first].2 { points[first].0 - step } else { points[first - 1].0 };
    points.drain(..first);
    Some(zero)
}
impl Plot {
    #[cfg(test)]
    pub(super) fn sliding(&self) -> (Option<Bounds<Pixels>>, u64, u64) {
        (self.shown.get(), self.slide, self.span)
    }

    pub fn percent() -> Self {
        let mut plot = Self::default();
        plot.scale(None);
        plot
    }

    pub fn cpu(end: u64, points: &[MonitorPoint]) -> Self {
        let mut plot = Self::percent();
        plot.end = end;
        plot.span = span(MonitorTier::Live);
        let mut points = points.iter().map(|p| (p.at as i64, value(p, "cpu", false), p.gap)).collect();
        plot.lines.push(Series {
            color: ChartBlue,
            dashed: false,
            rise: begin(&mut points, end, plot.span, SAMPLE),
            points,
        });
        plot
    }

    pub fn history(&mut self, key: &str, m: &store::MonitorStore) {
        let end = m.host.as_ref().map_or(0, |h| h.at);
        let source = (m.cursor, m.seeded);
        if self.end == end && self.tier == m.tier && self.source == source && !self.lines.is_empty() {
            return;
        }
        self.source = source;
        let contiguous = match m.tier {
            MonitorTier::Live => m.points.last().is_some_and(|p| !p.gap) && m.points.iter().rev().nth(1).is_some_and(|p| p.at == self.end),
            _ => self.end != 0 && !m.points.is_empty(),
        };
        self.slide = if self.tier == m.tier && contiguous {
            end.saturating_sub(self.end).min(1000)
        } else {
            0
        };
        self.tier = m.tier;
        self.end = end;
        self.span = span(m.tier);
        self.lines.clear();
        let bucket = monitor_bucket_width(m.tier);
        let mut add = |key, color, dashed| {
            let mut points: Points = m.points.iter().map(|p| (p.at as i64, value(p, key, dashed), p.gap)).collect();
            if let Some(width) = bucket
                && let Some(p) = m.points.last()
                && end.saturating_sub(p.at) >= width
            {
                points.push((end as i64, None, true));
            }
            let rise = begin(&mut points, end, self.span + self.slide, bucket.map_or(SAMPLE, |width| width as i64));
            self.lines.push(Series { color, dashed, points, rise });
        };
        let other = match key {
            "network" => Some("tx"),
            "io" => Some("written"),
            _ => None,
        };
        for (id, color) in std::iter::once((key, ChartBlue)).chain(other.map(|id| (id, ChartTeal))) {
            add(id, color, false);
            if m.tier != MonitorTier::Live && key != "gpu" {
                add(id, TextTertiary, true)
            }
        }
        match key {
            "network" | "io" => {
                let axis = if key == "network" { &m.network } else { &m.io };
                self.top = axis.top;
                self.ticks = vec![axis.top_text.clone(), axis.half_text.clone()];
            }
            _ => self.scale((key == "load").then_some(plain as Axis)),
        }
    }
    pub fn sample(&mut self, at: u64, number: Option<f64>, axis: Option<Axis>) {
        if self.end == at && !self.lines.is_empty() {
            return;
        }
        self.span = span(MonitorTier::Live);
        self.slide = if self.end == 0 { 0 } else { at.saturating_sub(self.end).min(1000) };
        self.end = at;
        if self.lines.is_empty() {
            self.lines.push(Series {
                color: ChartBlue,
                dashed: false,
                points: vec![],
                rise: None,
            })
        }
        let Series { points, rise, .. } = &mut self.lines[0];
        points.retain(|&(t, _, _)| t < at as i64 && t >= (at as i64 - self.span as i64));
        points.push((at as i64, number, points.is_empty()));
        *rise = begin(points, at, self.span + self.slide, SAMPLE);
        self.scale(axis);
    }
    pub fn relabel(&mut self) {
        if let Some(axis) = self.axis {
            (self.top, self.ticks) = axis(self.top)
        }
    }
    fn scale(&mut self, axis: Option<Axis>) {
        self.axis = axis;
        if axis.is_none() {
            self.top = 100.;
            self.ticks = vec!["100%".into(), String::new()]
        } else {
            self.top = self.peak();
            self.relabel()
        }
    }
    pub fn peak(&self) -> f64 {
        self.lines
            .iter()
            .filter(|l| !l.dashed)
            .flat_map(|l| l.points.iter().filter_map(|p| p.1))
            .fold(0., f64::max)
    }
    pub fn draw(&mut self, height: f32, theme: &Theme, animate: bool) -> Div {
        let scale = theme.metrics.scale;
        let shown = self.shown.clone();
        if !animate || shown.get().is_none() {
            self.slide = 0
        }
        let delay = self.slide;
        let end = self.end as i64;
        let ratio = delay as f32 / self.span.max(1) as f32;
        let line = ui::chart::line(&self.lines, (end - self.span as i64 - delay as i64, end), self.top, theme);
        let strip = div().absolute().h_full().w(relative(1. + ratio)).child(line);
        let strip = if delay > 0 {
            strip
                .with_animation(
                    ("slide", self.end),
                    Animation::new(Duration::from_millis(delay)).with_steps((delay as usize).div_ceil(50)),
                    move |e, p| e.left(relative(-ratio * p)),
                )
                .into_any_element()
        } else {
            strip.into_any_element()
        };
        div()
            .h(px(height * scale))
            .flex_none()
            .pt(px(6. * scale))
            .on_children_prepainted(move |bounds, w, _| shown.set(Some(bounds[0]).filter(|b| b.intersects(&w.content_mask().bounds))))
            .child(
                div()
                    .relative()
                    .overflow_hidden()
                    .size_full()
                    .child(strip)
                    .children(ui::chart::ticks(self.ticks.iter(), Panel, theme)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::wait_until,
        shell::tests::{open, shutdown},
    };
    use rokan_app::backend::mock::MockScenario;
    type Lines = Vec<Vec<(f64, f64)>>;

    fn traces(plot: &Plot) -> Vec<Lines> {
        let end = plot.end as i64;
        let window = (end - plot.span as i64, end);
        plot.lines.iter().map(|s| ui::chart::segments(s, window, plot.top)).collect()
    }

    #[gpui_kit::test]
    fn a_line_rises_from_zero_to_the_gap_that_it_starts_with(cx: &mut gpui_kit::TestAppContext) {
        let (root, _, cx) = open(cx, MockScenario::Showcase);
        root.read_with(cx, |s, _| s.core().sessions().open_local());
        wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len() >= 2));
        let monitor = root.read_with(cx, |s, _| s.features.monitor.clone());
        monitor.update(cx, |m, _| {
            let sample = m.points.iter().find(|p| p.rx.is_some()).unwrap().clone();
            let point = |at: u64, gap: bool, rate: Option<u64>| MonitorPoint {
                at,
                gap,
                rx: rate,
                rx_max: rate,
                tx: rate,
                tx_max: rate,
                ..sample.clone()
            };
            let mut plot = Plot::default();
            let mut show = |tier, end: u64, points: Vec<MonitorPoint>| {
                (m.tier, m.points, m.network.top) = (tier, points, 10.);
                m.host.as_mut().unwrap().at = end;
                plot.history("network", m);
                traces(&plot)
            };
            for (tier, step) in [(MonitorTier::Live, 1_000), (MonitorTier::Hour, 60_000), (MonitorTier::Day, 1_800_000)] {
                let (end, span) = (1_000 * step, span(tier));
                let x = |ago: u64| 1. - (ago * step) as f64 / span as f64;
                let first = [(0., 0.), (x(3), 0.), (x(3), 0.), (x(2), 0.4)];
                let points = |gap| {
                    vec![
                        point(end - 2 * step, true, Some(4)),
                        point(end - step, gap, Some(6)),
                        point(end, false, Some(8)),
                    ]
                };
                for lines in show(tier, end, points(false)) {
                    assert_eq!(lines.len(), 1, "{tier:?}: {lines:?}");
                    assert_eq!(lines[0][..4], first, "{tier:?}");
                }
                for lines in show(tier, end + 1, vec![]) {
                    assert_eq!(lines, [[(0., 0.), (1., 0.), (1., 0.)]], "{tier:?}: no data");
                }
                for lines in show(tier, end, points(true)) {
                    assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [4, 2], "{tier:?}: a gap stays open");
                }
                let old = |ago: u64| point(end - span - ago * step, true, Some(4));
                let mut kept = points(true);
                kept[0] = old(5);
                for (points, end, ago) in [(points(true).split_off(1), end + step, 2), (kept, end, 1)] {
                    for lines in show(tier, end, points) {
                        assert_eq!(lines.len(), 1, "{tier:?}: {lines:?}");
                        assert_eq!(lines[0][..4], [(0., 0.), (x(ago + 1), 0.), (x(ago + 1), 0.), (x(ago), 0.6)], "{tier:?}");
                    }
                }
                show(tier, end + step, vec![]);
                for lines in show(tier, end, vec![old(1), point(end - span + step, false, Some(6)), point(end, false, Some(8))]) {
                    assert_eq!(lines[0][0], (0., 0.5), "{tier:?}: the line comes from outside");
                }
            }
            let late = |gap| vec![point(998_000, gap, None), point(999_000, false, Some(4)), point(1_000_000, false, Some(6))];
            show(MonitorTier::Hour, 1, vec![]);
            for lines in show(MonitorTier::Live, 999_000, late(true)[..1].to_vec()) {
                assert_eq!(lines, [[(0., 0.), (1., 0.), (1., 0.)]], "nothing yet");
            }
            for lines in show(MonitorTier::Live, 1_000_000, late(true)) {
                assert_eq!(lines[0][0], (0., 0.));
                assert_eq!(lines[0].len(), 5, "a reading without a value is no sample: {lines:?}");
            }
            for from in [0, 1] {
                show(MonitorTier::Hour, 1, vec![]);
                for lines in show(MonitorTier::Live, 1_000_000, late(false).split_off(from)) {
                    assert!((lines[0][0].0 - (1. - 1. / 180.)).abs() < 1e-9, "older samples are gone: {lines:?}");
                }
            }
        });
        shutdown(&root, cx);
    }

    #[test]
    fn a_sampled_line_rises_from_zero_until_its_start_is_out_of_the_window() {
        let mut plot = Plot::default();
        for i in 0..=182 {
            plot.sample(10_000 + i * 1_000, Some(50.), None);
            let start = traces(&plot)[0][0][0];
            assert_eq!(start.1, if i < 180 { 0. } else { 0.5 }, "sample {i}");
            assert_eq!(plot.peak(), 50.);
        }
    }
}
