//! The lines of the graph and what they end in, the grid behind them, and how far a point is from a line. The numbers are
//! those of the board. `ARROW` is what the plan leaves between a line and a host, and the port of a line is drawn over the
//! edge of its host; its circle has an even size so that it stands in the middle of the line at every scale of the screen.
//! `between` is a plan on its way to the next one. A line that has more parts in one of the two has the missing ones at
//! its end, without a length.
use super::*;
use gpui_kit::{Bounds, PathBuilder, PathStyle, StrokeOptions, fill, quad};

const ARROW: f32 = 8.;
const TIP: f32 = 1.;
const HALF: f32 = 4.5;
const PORT: f32 = 5.;
const GRID: f32 = 24.;
const PARTS: usize = 16;
pub(super) const DIM: f32 = 0.35;

#[derive(Clone, Copy)]
pub(super) struct Look {
    pub line: Hsla,
    pub end: Hsla,
    pub port: Hsla,
    pub wide: bool,
    pub dotted: bool,
}

fn quiet(share: f32, theme: &Theme) -> Hsla {
    theme.color(Background).blend(theme.color(TextTertiary).opacity(share))
}

impl Look {
    pub fn plain(dotted: bool, theme: &Theme) -> Self {
        Self {
            line: quiet(0.68, theme),
            end: quiet(0.86, theme),
            port: quiet(0.86, theme),
            wide: false,
            dotted,
        }
    }
    pub fn strong(ink: Hsla) -> Self {
        Self {
            line: ink,
            end: ink,
            port: ink,
            wide: true,
            dotted: false,
        }
    }
}

fn at(origin: Point<Pixels>, place: TopologyPoint) -> Point<Pixels> {
    origin + point(px(place.x), px(place.y))
}

fn stroke(look: &Look, theme_line: f32) -> PathBuilder {
    let wide = look.wide || look.dotted;
    let path = PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: if wide { theme_line } else { theme_line * 0.75 },
        line_cap: gpui_kit::LineCap::Round,
        ..Default::default()
    }));
    if look.dotted { path.dash_array(&[px(1.), px(5.)]) } else { path }
}

pub(super) fn course(line: &TopologyLine, look: &Look, width: f32, origin: Point<Pixels>, w: &mut Window) {
    let mut path = stroke(look, width);
    path.move_to(at(origin, line.start));
    for curve in &line.curves {
        path.cubic_bezier_to(at(origin, curve.to), at(origin, curve.c1), at(origin, curve.c2))
    }
    if let Ok(path) = path.build() {
        w.paint_path(path, look.line)
    }
}

fn head(tip: Point<Pixels>, right: bool, half: f32, scale: f32, ink: Hsla, w: &mut Window) {
    let side = if right { scale } else { -scale };
    let back = |along: f32, aside: f32| tip + point(px(-side * along), px(aside * scale));
    let mut path = PathBuilder::fill();
    path.move_to(back(0., 0.));
    path.line_to(back(ARROW, -half));
    path.curve_to(back(ARROW, half), back(ARROW - 2., 0.));
    path.close();
    if let Ok(path) = path.build() {
        w.paint_path(path, ink)
    }
}

pub(super) fn ends(line: &TopologyLine, look: &Look, width: f32, ground: Hsla, origin: Point<Pixels>, w: &mut Window) {
    for arrow in &line.arrows {
        let gap = px(if arrow.right { -TIP } else { TIP });
        head(at(origin, arrow.tip) + point(gap, px(0.)), arrow.right, HALF, 1., look.end, w)
    }
    for port in &line.dots {
        let place = Bounds::centered_at(at(origin, *port), size(px(2. * PORT), px(2. * PORT)));
        w.paint_quad(quad(place, px(PORT), ground, px(width * 0.75), look.port, Default::default()))
    }
}

pub(super) fn pull(from: Point<Pixels>, to: Point<Pixels>, look: &Look, width: f32, w: &mut Window) {
    let reach = px(f32::from((to.x - from.x).abs()).max(40.) * 0.55);
    let mut path = stroke(look, width);
    path.move_to(from);
    path.cubic_bezier_to(to, from + point(reach, px(0.)), to - point(reach, px(0.)));
    if let Ok(path) = path.build() {
        w.paint_path(path, look.line)
    }
}

pub(super) fn sample(dotted: bool, theme: &Theme) -> impl IntoElement + use<> {
    let m = &theme.metrics;
    let (look, width, scale) = (Look::plain(dotted, theme), m.accent_line, m.scale);
    canvas(
        |_, _, _| (),
        move |area, _, w, _| {
            let (from, tip) = (point(area.left(), area.center().y), point(area.right(), area.center().y));
            let mut path = stroke(&look, width);
            path.move_to(from);
            path.line_to(tip - point(px(ARROW * scale), px(0.)));
            if let Ok(path) = path.build() {
                w.paint_path(path, look.end)
            }
            head(tip, true, ARROW / 2., scale, look.end, w)
        },
    )
    .flex_none()
    .w(px(m.h28))
    .h(px(m.spacing[1]))
}

pub(super) struct Ground(pub Entity<Store>);
impl Render for Ground {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ink = self.0.read(cx).theme().color(Separator).opacity(0.7);
        let paint = move |area: Bounds<Pixels>, _, w: &mut Window, _: &mut App| {
            w.paint_layer(area, |w| {
                let count = |length: Pixels| (f32::from(length) / GRID).ceil() as usize;
                for row in 0..count(area.size.height) {
                    for column in 0..count(area.size.width) {
                        let place = point(px(column as f32 * GRID + GRID / 2.), px(row as f32 * GRID + GRID / 2.));
                        let dot = Bounds::centered_at(area.origin + place, size(px(2.), px(2.)));
                        w.paint_quad(fill(dot, ink).corner_radii(px(1.)))
                    }
                }
            })
        };
        canvas(|_, _, _| (), paint).size_full()
    }
}

fn mix(a: f32, b: f32, share: f32) -> f32 {
    a + (b - a) * share
}

fn move_to(a: TopologyPoint, b: TopologyPoint, share: f32) -> TopologyPoint {
    TopologyPoint {
        x: mix(a.x, b.x, share),
        y: mix(a.y, b.y, share),
    }
}

fn last(line: &TopologyLine) -> TopologyPoint {
    line.curves.last().map_or(line.start, |curve| curve.to)
}

fn line_between(a: &TopologyLine, b: &TopologyLine, share: f32) -> TopologyLine {
    let part = |line: &TopologyLine, i: usize| {
        let end = last(line);
        line.curves.get(i).copied().unwrap_or(TopologyCurve { c1: end, c2: end, to: end })
    };
    let curves = (0..a.curves.len().max(b.curves.len())).map(|i| {
        let (a, b) = (part(a, i), part(b, i));
        TopologyCurve {
            c1: move_to(a.c1, b.c1, share),
            c2: move_to(a.c2, b.c2, share),
            to: move_to(a.to, b.to, share),
        }
    });
    let mut moved = TopologyLine {
        start: move_to(a.start, b.start, share),
        curves: curves.collect(),
        arrows: vec![],
        dots: vec![],
    };
    let (start, stop) = (moved.start, last(&moved));
    let follow = |place: TopologyPoint| {
        let (first, end) = (b.start, last(b));
        let (old, new) = if (place.x - first.x).abs() < (place.x - end.x).abs() {
            (first, start)
        } else {
            (end, stop)
        };
        TopologyPoint {
            x: place.x + new.x - old.x,
            y: place.y + new.y - old.y,
        }
    };
    let arrow = |arrow: &TopologyArrow| TopologyArrow {
        tip: follow(arrow.tip),
        ..*arrow
    };
    moved.arrows = b.arrows.iter().map(arrow).collect();
    moved.dots = b.dots.iter().copied().map(follow).collect();
    moved
}

pub(super) fn between(a: &TopologyPlan, b: &TopologyPlan, share: f32) -> TopologyPlan {
    let points = |a: &[TopologyPoint], b: &[TopologyPoint]| a.iter().zip(b).map(|(a, b)| move_to(*a, *b, share)).collect();
    TopologyPlan {
        hosts: points(&a.hosts, &b.hosts),
        labels: points(&a.labels, &b.labels),
        lines: a.lines.iter().zip(&b.lines).map(|(a, b)| line_between(a, b, share)).collect(),
        ..*b
    }
}

pub(super) fn distance(line: &TopologyLine, x: f32, y: f32) -> f32 {
    let mut from = line.start;
    let mut nearest = f32::INFINITY;
    for TopologyCurve { c1, c2, to } in &line.curves {
        let start = from;
        for i in 1..=PARTS {
            let t = i as f32 / PARTS as f32;
            let on = |a: f32, b: f32, c: f32, d: f32| {
                let u = 1. - t;
                u * u * u * a + 3. * u * u * t * b + 3. * u * t * t * c + t * t * t * d
            };
            let next = TopologyPoint {
                x: on(start.x, c1.x, c2.x, to.x),
                y: on(start.y, c1.y, c2.y, to.y),
            };
            let (dx, dy) = (next.x - from.x, next.y - from.y);
            let along = (((x - from.x) * dx + (y - from.y) * dy) / (dx * dx + dy * dy).max(f32::EPSILON)).clamp(0., 1.);
            nearest = nearest.min((x - from.x - dx * along).hypot(y - from.y - dy * along));
            from = next
        }
    }
    nearest
}
