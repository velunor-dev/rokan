//! Mirrors RokanViews/Monitor/Chart.swift and Components/SmoothAreaChart.swift.
//! Timestamps and gap-before flags belong to samples. A lone sample only marks the edge.
//! The scrolling strip extends past the viewport. Bezier x is linear, so evaluate y at the visible edge.
//! A series with a `rise` has no data up to that time: its line runs at zero to there and is joined to the first sample.
//! The zero is there twice, as a repeated point keeps its height and is flat. A `rise` with no samples is a line at zero
//! without an end marker. A gap before the first sample means nothing.
//!
//! A `Trace` is the latency of a target. It passes through its values, so that the point under the pointer lies on it,
//! and ends at a part without a reply. It keeps its paths until its place or the scale changes, and gpui keeps their
//! tiles as long as the paths are the same ones, so another frame or another point under the pointer builds nothing.
use crate::theme::{Theme, ThemeColorName};
use gpui_kit::{Bounds, Div, IntoElement, Path, PathBuilder, Pixels, Window, canvas, div, fill, point, prelude::*, px, relative, size};
use rokan_app::latency::{LatencyChart, LatencyTone};
use std::{cell::RefCell, rc::Rc};

pub struct Series {
    pub points: Vec<(i64, Option<f64>, bool)>,
    pub color: ThemeColorName,
    pub dashed: bool,
    pub rise: Option<i64>,
}

type Point = (f64, f64);
pub(crate) fn segments(series: &Series, (start, end): (i64, i64), top: f64) -> Vec<Vec<Point>> {
    let mut lines = Vec::new();
    if end <= start {
        return lines;
    }
    let top = if top > 0. { top } else { 1. };
    let mut line = Vec::with_capacity(series.points.len() + 1);
    let mut previous: Option<Point> = None;
    let zeros = series
        .rise
        .into_iter()
        .flat_map(|at| [2 * start - end, at, at])
        .map(|time| (time, Some(0.), false));
    let samples = series.points.iter().enumerate().map(|(i, &(time, value, gap))| (time, value, gap && i > 0));
    for (time, value, gap) in zeros.chain(samples) {
        if gap || value.is_none() {
            if line.len() > 1 {
                lines.push(std::mem::take(&mut line))
            } else {
                line.clear()
            }
            previous = None;
        }
        let Some(value) = value else { continue };
        let x = (time - start) as f64 / (end - start) as f64;
        let y = (value / top).clamp(0., 1.);
        if let Some((a, b)) = previous {
            let crossing = |edge: f64| (edge, b + (y - b) * (edge - a) / (x - a));
            if a < 0. && x > 0. {
                line.push(crossing(0.))
            }
            if a < 1. && x > 1. {
                line.push(crossing(1.))
            }
        }
        if x > 1. {
            break;
        }
        if x >= 0. {
            line.push((x, y))
        }
        previous = Some((x, y));
    }
    if let Some(&(x, y)) = line.last() {
        if line.len() == 1 {
            line[0].0 = 1.;
        } else if x < 1. {
            line.push((1., y))
        }
        lines.push(line)
    }
    lines
}

fn curve(points: &[Point], emit: impl FnMut(Point, Point, Point)) {
    let last = points.len().saturating_sub(1);
    let smooth = |i: usize| {
        let (x, y) = points[i];
        if i == 0 || i == last || points[i] == points[i - 1] || points[i] == points[i + 1] {
            return y;
        }
        let (a, b) = points[i - 1];
        let (c, d) = points[i + 1];
        let value = (b + 2. * y + d) / 4.;
        if c != points[last].0 {
            return value;
        }
        if d == y {
            return y;
        }
        y + (value - y) * ((c - x) / (x - a)).min(1.)
    };
    bend(points, smooth, emit)
}

fn bend(points: &[Point], height: impl Fn(usize) -> f64, mut emit: impl FnMut(Point, Point, Point)) {
    if points.len() < 2 {
        return;
    }
    let last = points.len() - 1;
    let slope = |dx: f64, dy: f64| if dx > 0. { dy / dx } else { 0. };
    let mut y = points[0].1;
    let mut next = height(1);
    let mut tangent = slope(points[1].0 - points[0].0, next - y);
    for i in 1..=last {
        let x = points[i].0;
        let width = x - points[i - 1].0;
        let a = slope(width, next - y);
        let after = height((i + 1).min(last));
        let b = if i == last { a } else { slope(points[i + 1].0 - x, after - next) };
        let end = if a * b > 0. { 2. * a * b / (a + b) } else { 0. };
        let dx = width / 3.;
        emit((x - 2. * dx, y + tangent * dx), (x - dx, next - end * dx), (x, next));
        tangent = end;
        y = next;
        next = after;
    }
}

#[derive(Default)]
struct Shapes {
    place: Bounds<Pixels>,
    stroke: Pixels,
    lines: Vec<Path>,
    bands: Vec<Path>,
    dots: Vec<(gpui_kit::Point<Pixels>, Pixels)>,
}

#[derive(Default)]
struct Course {
    averages: Vec<Option<f64>>,
    reach: Vec<(f64, f64)>,
    losses: Vec<f32>,
    stroke: f32,
    shapes: RefCell<Shapes>,
    #[cfg(test)]
    built: std::cell::Cell<usize>,
}

#[derive(Clone, Default)]
pub struct Trace(Rc<Course>);

impl Trace {
    pub fn of(chart: &LatencyChart) -> Self {
        let part = |value: f32| f64::from(value / chart.top);
        Self(Rc::new(Course {
            averages: chart.points.iter().map(|dot| dot.average.map(part)).collect(),
            reach: chart.points.iter().map(|dot| (part(dot.min), part(dot.max))).collect(),
            losses: chart.points.iter().map(|dot| dot.loss).collect(),
            stroke: 0.75,
            ..Course::default()
        }))
    }

    pub fn spark(values: &[Option<f32>]) -> Self {
        Self(Rc::new(Course {
            averages: values.iter().map(|value| value.map(f64::from)).collect(),
            stroke: 0.625,
            ..Course::default()
        }))
    }

    pub fn draw(&self, at: Option<usize>, surface: ThemeColorName, t: &Theme) -> impl IntoElement + use<> {
        let course = self.0.clone();
        let bar = t.metrics.radius_bar;
        let [blue, warn, cursor, ground] =
            [ThemeColorName::ChartBlue, ThemeColorName::StatusWarn, ThemeColorName::TextTertiary, surface].map(|name| t.color(name));
        canvas(
            |_, _, _| (),
            move |place, _, w, _| {
                course.build(place, px(course.stroke * bar), px(1.25 * bar));
                let shapes = course.shapes.borrow();
                for band in &shapes.bands {
                    w.paint_path(band.clone(), blue.opacity(0.2))
                }
                for line in &shapes.lines {
                    w.paint_path(line.clone(), blue)
                }
                for (i, loss) in course.losses.iter().enumerate().filter(|(_, loss)| **loss > 0.) {
                    let area = size(px(1.5 * bar), px(14. * bar * loss));
                    let corner = point(course.x(i, place) - area.width / 2., place.bottom() - area.height);
                    w.paint_quad(fill(Bounds::new(corner, area), warn.opacity(0.8)))
                }
                for &(at, radius) in &shapes.dots {
                    dot(at, radius, blue, w)
                }
                let Some(i) = at.filter(|i| *i < course.averages.len()) else { return };
                let x = course.x(i, place);
                let line = Bounds::new(point(x - px(bar / 4.), place.top()), size(px(bar / 2.), place.size.height));
                w.paint_quad(fill(line, cursor));
                if let Some(value) = course.averages[i] {
                    let center = point(x, Course::y(value, place));
                    dot(center, px(2. * bar), ground, w);
                    dot(center, px(1.25 * bar), blue, w)
                }
            },
        )
        .size_full()
    }

    #[cfg(test)]
    pub(crate) fn built(&self) -> usize {
        self.0.built.get()
    }
}

fn dot(at: gpui_kit::Point<Pixels>, radius: Pixels, ink: gpui_kit::Hsla, w: &mut Window) {
    let place = Bounds::new(point(at.x - radius, at.y - radius), size(radius * 2., radius * 2.));
    w.paint_quad(fill(place, ink).corner_radii(radius))
}

impl Course {
    fn x(&self, i: usize, place: Bounds<Pixels>) -> Pixels {
        place.left() + place.size.width * (i as f32 / (self.averages.len() - 1).max(1) as f32)
    }

    fn y(value: f64, place: Bounds<Pixels>) -> Pixels {
        place.bottom() - place.size.height * value as f32
    }

    fn build(&self, place: Bounds<Pixels>, stroke: Pixels, end: Pixels) {
        let mut shapes = self.shapes.borrow_mut();
        if (shapes.place, shapes.stroke) == (place, stroke) {
            return;
        }
        #[cfg(test)]
        self.built.set(self.built.get() + 1);
        *shapes = Shapes {
            place,
            stroke,
            ..Shapes::default()
        };
        let span = (self.averages.len().max(2) - 1) as f64;
        let mut first = 0;
        for run in self.averages.chunk_by(|a, b| a.is_some() == b.is_some()) {
            let from = first;
            first += run.len();
            if run[0].is_none() {
                continue;
            }
            let trace = |value: &dyn Fn(usize) -> f64| -> Vec<Point> { (from..first).map(|i| (i as f64 / span, value(i))).collect() };
            let project = |(x, y): Point| point(place.left() + place.size.width * x as f32, Self::y(y, place));
            let line = trace(&|i| self.averages[i].unwrap_or_default());
            let last = project(line[line.len() - 1]);
            if first == self.averages.len() && !self.reach.is_empty() {
                shapes.dots.push((last, end))
            } else if run.len() == 1 {
                shapes.dots.push((last, stroke))
            }
            if run.len() == 1 {
                continue;
            }
            let mut path = PathBuilder::stroke(stroke);
            path.move_to(project(line[0]));
            bend(&line, |i| line[i].1, |a, b, p| path.cubic_bezier_to(project(p), project(a), project(b)));
            shapes.lines.extend(path.build());
            if self.reach.is_empty() {
                continue;
            }
            let [low, high] = [trace(&|i| self.reach[i].0), trace(&|i| self.reach[i].1)];
            let mut band = PathBuilder::fill();
            band.move_to(project(high[0]));
            bend(&high, |i| high[i].1, |a, b, p| band.cubic_bezier_to(project(p), project(a), project(b)));
            let mut back = vec![];
            let mut start = low[0];
            bend(&low, |i| low[i].1, |a, b, p| back.push((std::mem::replace(&mut start, p), b, a)));
            band.line_to(project(start));
            for (p, a, b) in back.into_iter().rev() {
                band.cubic_bezier_to(project(p), project(a), project(b))
            }
            band.close();
            shapes.bands.extend(band.build());
        }
    }
}

pub fn tone(tone: LatencyTone, plain: ThemeColorName) -> ThemeColorName {
    match tone {
        LatencyTone::Plain => plain,
        LatencyTone::Muted => ThemeColorName::TextTertiary,
        LatencyTone::Warning => ThemeColorName::StatusWarn,
        LatencyTone::Alert => ThemeColorName::TextAlert,
    }
}

pub fn ticks<'a>(texts: impl Iterator<Item = &'a String>, surface: ThemeColorName, t: &Theme) -> impl Iterator<Item = Div> {
    let m = &t.metrics;
    texts.enumerate().map(move |(i, text)| {
        div()
            .absolute()
            .top(relative(i as f32 * 0.5))
            .w_full()
            .border_t(px(m.separator))
            .border_color(t.color(ThemeColorName::Text).opacity(0.12))
            .pl(px(m.spacing[1]))
            .flex()
            .when(!text.is_empty(), |e| {
                e.child(
                    div()
                        .bg(t.color(surface))
                        .text_color(t.color(ThemeColorName::TextTertiary))
                        .text_size(px(10. * m.scale))
                        .child(text.clone()),
                )
            })
    })
}

pub fn line(series: &[Series], window: (i64, i64), top: f64, t: &Theme) -> impl IntoElement + use<> {
    let paths: Vec<_> = series
        .iter()
        .map(|s| {
            (
                segments(s, window, top),
                t.color(s.color),
                s.dashed,
                s.color == ThemeColorName::ChartBlue,
                !s.dashed && !s.points.is_empty(),
            )
        })
        .collect();
    let width = px(t.metrics.radius_bar * 0.75);
    let radius = px(t.metrics.radius_bar * 1.25);
    let dash = px(t.metrics.spacing[1]);
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let project = |(x, y): Point| point(bounds.left() + bounds.size.width * x as f32, bounds.bottom() - bounds.size.height * y as f32);
            let right = bounds.right().min(w.content_mask().bounds.right());
            for (lines, ink, dashed, blue, marked) in paths {
                for points in lines {
                    let first = points[0];
                    let mut previous = project(first);
                    let mut marker = (previous.x == right).then_some(previous);
                    let mut stroke = PathBuilder::stroke(width);
                    if dashed {
                        stroke = stroke.dash_array(&[dash, dash])
                    }
                    stroke.move_to(project(first));
                    let mut area = (blue && !dashed && points.len() > 1).then(PathBuilder::fill);
                    if let Some(path) = &mut area {
                        path.move_to(project(first))
                    }
                    curve(&points, |a, b, p| {
                        let (a, b, p) = (project(a), project(b), project(p));
                        if marked && previous.x < right && right <= p.x {
                            let t = (right - previous.x) / (p.x - previous.x);
                            let u = 1. - t;
                            let y = previous.y * (u * u * u) + a.y * (3. * u * u * t) + b.y * (3. * u * t * t) + p.y * (t * t * t);
                            marker = Some(point(right, y));
                        }
                        previous = p;
                        stroke.cubic_bezier_to(p, a, b);
                        if let Some(path) = &mut area {
                            path.cubic_bezier_to(p, a, b)
                        }
                    });
                    if let Some(mut path) = area {
                        path.line_to(project((points.last().unwrap().0, 0.)));
                        path.line_to(project((first.0, 0.)));
                        path.close();
                        if let Ok(path) = path.build() {
                            w.paint_path(path, ink.opacity(0.12))
                        }
                    }
                    if points.len() > 1
                        && let Ok(path) = stroke.build()
                    {
                        w.paint_path(path, ink)
                    }
                    if marked && let Some(p) = marker {
                        let bounds = Bounds::new(point(p.x - radius, p.y - radius), size(radius * 2., radius * 2.));
                        w.paint_quad(fill(bounds, ink).corner_radii(radius));
                    }
                }
            }
        },
    )
    .size_full()
}

#[test]
fn segments_split_gaps_and_clip() {
    let mut s = Series {
        points: vec![
            (0, Some(0.), false),
            (4, Some(4.), false),
            (5, None, false),
            (6, Some(6.), false),
            (7, Some(7.), true),
            (11, Some(3.), false),
        ],
        color: ThemeColorName::ChartBlue,
        dashed: false,
        rise: None,
    };
    let lines = segments(&s, (2, 9), 10.);
    assert_eq!(lines, vec![vec![(0., 0.2), (2. / 7., 0.4)], vec![(5. / 7., 0.7), (1., 0.5)]]);
    s.points.pop();
    assert_eq!(segments(&s, (2, 9), 10.).last().unwrap().as_slice(), &[(1., 0.7)]);
    for missing in [false, true] {
        s.points = vec![(699_000, Some(1.), false), (701_000, Some(3.), !missing), (999_000, Some(4.), false)];
        if missing {
            s.points.insert(1, (700_000, None, false));
        }
        assert_eq!(segments(&s, (700_000, 1_000_000), 10.)[0][0], (1. / 300., 0.3));
    }
    s.points = vec![(1_000_000, Some(1.), false)];
    assert_eq!(segments(&s, (700_000, 1_000_000), 10.), vec![vec![(1., 0.1)]]);
}
#[test]
fn curve_is_monotone() {
    let points = [(0., 0.), (1., 1.), (2., 0.), (3., 0.), (4., 1.)];
    let mut last = 0.;
    let mut ends = vec![];
    curve(&points, |a, b, p| {
        for (_, v) in [a, b] {
            assert!((v - last) * (v - p.1) <= 0.)
        }
        last = p.1;
        ends.push(last)
    });
    assert_eq!(ends, [0.5, 0.25, 0.25, 1.]);
    for step in [1_000., 60_000., 1_800_000.] {
        let points = [(0., 30.), (step, 40.), (2. * step, 80.), (2. * step + 1., 80.)];
        let mut heights = vec![];
        curve(&points, |a, b, p| heights.extend([a.1, b.1, p.1]));
        assert_eq!(&heights[heights.len() - 4..], &[80.; 4]);
    }
}
#[test]
fn a_curve_leaves_a_repeated_zero_flat() {
    let mut heights = vec![];
    curve(&[(0., 0.), (5., 0.), (5., 0.), (6., 0.4), (7., 0.6), (8., 0.6)], |a, b, p| {
        heights.push([a.1, b.1, p.1])
    });
    assert_eq!(heights[..2], [[0.; 3]; 2]);
    assert_eq!(heights[2][0], 0.);
    assert!(
        heights[2][1] > 0. && (heights[2][2] - 0.35).abs() < 1e-9,
        "the first sample is smoothed: {heights:?}"
    );
}

pub const RECENT_ZERO: f32 = 2. / 3.;

fn recent_heights(received: &[Option<u64>], sent: &[Option<u64>]) -> (u64, [Vec<Option<f32>>; 2]) {
    let first = received.iter().position(Option::is_some).unwrap_or(received.len());
    let (received, sent) = (&received[first..], &sent[first..]);
    let peak = received.iter().chain(sent).flatten().max().copied().unwrap_or_default();
    let top = peak as f64 * 1.2;
    let heights = [(received, -RECENT_ZERO), (sent, 1. - RECENT_ZERO)]
        .map(|(rates, reach)| rates.iter().map(|r| r.map(|v| RECENT_ZERO + reach * (v as f64 / top.max(1.)) as f32)).collect());
    (top.round() as u64, heights)
}

pub fn recent(received: &[Option<u64>], sent: &[Option<u64>], t: &Theme) -> (u64, impl IntoElement + use<>) {
    use ThemeColorName::*;
    use gpui_kit::{Bounds, fill, size};
    let (top, heights) = recent_heights(received, sent);
    let [down, up, hairline, border] = [TextSecondary, StatusInfo, Hairline, Border].map(|name| t.color(name));
    let pixel = t.metrics.separator;
    let plot = canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let width = px(pixel / w.scale_factor());
            let y = |fraction| bounds.top() + bounds.size.height * fraction;
            for (fraction, ink) in [(0., hairline), (RECENT_ZERO / 2., hairline), (RECENT_ZERO, border), (1., hairline)] {
                let line = point(bounds.left(), y(fraction).min(bounds.bottom() - width));
                w.paint_quad(fill(Bounds::new(line, size(bounds.size.width, width)), ink));
            }
            for (values, ink) in heights.iter().zip([down, up]) {
                let step = bounds.size.width / values.len().saturating_sub(1).max(1) as f32;
                let x = |i: usize| bounds.left() + step * i as f32;
                let mut offset = 0;
                for run in values.chunk_by(|a, b| a.is_some() == b.is_some()) {
                    let start = offset;
                    offset += run.len();
                    if run.len() < 2 || run[0].is_none() {
                        continue;
                    }
                    let mut stroke = PathBuilder::stroke(width);
                    let mut area = PathBuilder::fill();
                    let first = point(x(start), y(run[0].unwrap()));
                    stroke.move_to(first);
                    area.move_to(first);
                    for (i, value) in run.iter().enumerate().skip(1) {
                        let p = point(x(start + i), y(value.unwrap()));
                        stroke.line_to(p);
                        area.line_to(p);
                    }
                    area.line_to(point(x(offset - 1), y(RECENT_ZERO)));
                    area.line_to(point(first.x, y(RECENT_ZERO)));
                    area.close();
                    if let Ok(path) = area.build() {
                        w.paint_path(path, ink.opacity(0.12))
                    }
                    if let Ok(path) = stroke.build() {
                        w.paint_path(path, ink)
                    }
                }
            }
        },
    )
    .size_full();
    (top, plot)
}

#[test]
fn recent_traffic_shares_scale_and_preserves_gaps() {
    let (top, [down, up]) = recent_heights(&[None, Some(100), None, Some(0)], &[None, Some(10), None, Some(50)]);
    assert_eq!(top, 120);
    assert_eq!(down.len(), 3);
    assert_eq!((down[1], up[1]), (None, None));
    assert_eq!(down[2], Some(2. / 3.));
    assert!((down[0].unwrap() - 1. / 9.).abs() < 1e-6);
    assert!((up[0].unwrap() - 25. / 36.).abs() < 1e-6);
    assert!((up[2].unwrap() - 29. / 36.).abs() < 1e-6);
    let (top, [down, up]) = recent_heights(&[Some(0)], &[Some(0)]);
    assert_eq!(top, 0);
    assert_eq!(down, [Some(2. / 3.)]);
    assert_eq!(up, down);
    assert_eq!(recent_heights(&[Some(1)], &[Some(30)]).0, 36);
}

#[test]
fn recent_traffic_paints_filled_areas_on_both_sides_of_zero() {
    use crate::bridge::{asset_app, quiet};
    use gpui_kit::{Context, Window, div};
    use rokan_app::backend::mock::MockScenario;
    struct Chart(Theme);
    impl Render for Chart {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (_, plot) = recent(&[Some(60), Some(150), Some(90)], &[Some(4), Some(10), Some(6)], &self.0);
            div().w_full().h(px(self.0.metrics.chart_height)).child(plot)
        }
    }
    let core = quiet(MockScenario::Showcase);
    let theme = Theme::new(&core.settings().theme());
    core.shutdown();
    let mut app = asset_app();
    let mut window = app.open_window(|_, _| Chart(theme));
    window.draw();
    window.update(|chart, w, _| {
        let zero = px(chart.0.metrics.chart_height * RECENT_ZERO).scale(w.scale_factor());
        let paths = &w.painted_scene().paths;
        assert_eq!(paths.len(), 4);
        let above = paths.iter().filter(|p| p.painted_bounds().center().y < zero).count();
        assert_eq!(above, 2);
    });
}

#[test]
fn a_trace_breaks_at_a_gap_and_is_built_once_for_a_place() {
    use crate::bridge::{asset_app, quiet};
    use gpui_kit::Context;
    use rokan_app::{backend::mock::MockScenario, latency::LatencyDot};
    struct Chart(Theme, Trace, Option<usize>);
    impl Render for Chart {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let plot = self.1.draw(self.2, ThemeColorName::Panel, &self.0);
            div().w_full().h(px(self.0.metrics.chart_height)).child(plot)
        }
    }
    let core = quiet(MockScenario::Showcase);
    let theme = Theme::new(&core.settings().theme());
    core.shutdown();
    let dot = |average: Option<f32>, loss| LatencyDot {
        at: 0,
        gap: average.is_none(),
        min: average.map_or(0., |v| v - 10.),
        average,
        max: average.map_or(0., |v| v + 10.),
        loss,
    };
    let trace = Trace::of(&LatencyChart {
        start: 0,
        end: 300,
        step: 60,
        points: vec![dot(Some(40.), 0.), dot(Some(60.), 0.5), dot(None, 0.), dot(Some(50.), 0.), dot(Some(20.), 0.)],
        top: 100.,
        top_text: String::new(),
        half_text: String::new(),
    });
    let mut app = asset_app();
    let mut window = app.open_window(|_, _| Chart(theme, trace.clone(), None));
    window.draw();
    window.update(|chart, w, _| {
        let scene = w.painted_scene();
        assert_eq!(scene.paths.len(), 4, "a band and a line on both sides of the gap");
        let warn = chart.0.color(ThemeColorName::StatusWarn).opacity(0.8);
        let bars: Vec<_> = scene.quads.iter().filter(|quad| quad.background.as_solid() == Some(warn)).collect();
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].bounds.size.height, px(14. * chart.0.metrics.scale).scale(w.scale_factor()));
    });
    for point in [Some(1), Some(2), None] {
        window.update(|chart, _, cx| {
            chart.2 = point;
            cx.notify()
        });
        window.draw();
    }
    assert_eq!(trace.built(), 1);
}
