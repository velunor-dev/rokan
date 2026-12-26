//! Where the hosts of the topology stand and how the lines between them run. The same hosts and links always give the
//! same plan, and nothing in it overlaps.
//!
//! Hosts stand in the even columns and labels in the odd ones, so neither gets in the way of the other. Traffic goes from
//! left to right: every host stands one column of hosts before the first that it forwards to, and a target that leads
//! nowhere moves up to the last of its entries. In a cycle the host that comes first stands on the left. A line has its
//! label in the column after its left end and takes a lane through each further column that it crosses.
//!
//! The order within a column follows the mean place of the neighbors. Then every column is pulled toward its neighbors
//! while its rooms are kept: what would get too close moves as one block. The parts of a long line pull each other harder
//! than anything else does, and at the end a line that is nearly straight becomes so. That is worked out in `f64`: in `f32`
//! the rounding decides between equal means, which gave some graphs twice the crossings.
//!
//! All sizes are those of the interface. `label_width` is that of the widest label with all its lines, `label_widths` are
//! those of the boxes that the lines run into. `label_above` and `label_below` are measured from the middle of that box.
//! The point of a host or a label is its upper left corner, and a label is centered in `label_width`.
//!
//! `LANE` is half the height that a line keeps free where it crosses a column, and `EDGE` how far it runs under the box
//! of its label. Two hosts whose heights differ by no more than `LEVEL` get the same one. The hosts come first among
//! the nodes, in their order.

use std::cmp::Ordering;

const PULL: f32 = 0.55;
const ARROW: f32 = 8.0;
const DOT: f32 = 4.0;
const LANE: f64 = 6.0;
const EDGE: f32 = 3.0;
const HOSTS_APART: f64 = 28.0;
const APART: f64 = 14.0;
const TURNS: usize = 8;
const PULLS: usize = 40;
const STRAIGHT: f64 = 12.0;
const LEVEL: f64 = 6.0;

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologySizes {
    pub host_width: f32,
    pub host_height: f32,
    pub label_width: f32,
    pub label_above: f32,
    pub label_below: f32,
    pub gap: f32,
    pub label_widths: Vec<f32>,
}

/// The entry and the target by their places among the hosts. `both`: there are forwards in the other direction too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyEnds {
    pub from: u32,
    pub to: u32,
    pub both: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyCurve {
    pub c1: TopologyPoint,
    pub c2: TopologyPoint,
    pub to: TopologyPoint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyArrow {
    pub tip: TopologyPoint,
    pub right: bool,
}

/// `dots` are where the line leaves a host. There is none where an arrow of any line arrives.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyLine {
    pub start: TopologyPoint,
    pub curves: Vec<TopologyCurve>,
    pub arrows: Vec<TopologyArrow>,
    pub dots: Vec<TopologyPoint>,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyPlan {
    pub hosts: Vec<TopologyPoint>,
    pub labels: Vec<TopologyPoint>,
    pub lines: Vec<TopologyLine>,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TopologyItem {
    Host { index: u32 },
    Link { index: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TopologyStep {
    Left,
    Right,
    Up,
    Down,
}

struct Node {
    column: usize,
    above: f64,
    below: f64,
    sides: [Vec<usize>; 2],
}

struct Grid {
    hosts: usize,
    nodes: Vec<Node>,
    columns: Vec<Vec<usize>>,
    y: Vec<f64>,
}

struct Chain {
    nodes: Vec<usize>,
    ahead: bool,
}

struct Walk<'a> {
    links: &'a [(usize, usize)],
    depth: Vec<Option<usize>>,
    open: Vec<bool>,
    back: Vec<bool>,
}

impl Walk<'_> {
    fn visit(&mut self, host: usize) -> usize {
        if let Some(depth) = self.depth[host] {
            return depth;
        }
        self.open[host] = true;
        let mut depth = 0;
        for i in 0..self.links.len() {
            let (from, to) = self.links[i];
            if from != host {
                continue;
            }
            if self.open[to] {
                self.back[i] = true;
            } else {
                depth = depth.max(1 + self.visit(to));
            }
        }
        self.open[host] = false;
        self.depth[host] = Some(depth);
        depth
    }
}

fn columns(hosts: usize, links: &[(usize, usize)]) -> Vec<usize> {
    let mut walk = Walk {
        links,
        depth: vec![None; hosts],
        open: vec![false; hosts],
        back: vec![false; links.len()],
    };
    let depths: Vec<_> = (0..hosts).map(|host| walk.visit(host)).collect();
    let far = depths.iter().max().copied().unwrap_or_default();
    let columns: Vec<_> = depths.iter().map(|depth| 2 * (far - depth)).collect();
    let column = |host: usize| {
        let leads = links.iter().any(|(from, _)| *from == host);
        let entries = links.iter().zip(&walk.back).filter(|((_, to), back)| *to == host && !**back);
        let last = entries.map(|((from, _), _)| columns[*from]).max();
        last.filter(|_| !leads).map_or(columns[host], |last| last + 2)
    };
    (0..hosts).map(column).collect()
}

impl Grid {
    fn new(hosts: usize, links: &[(usize, usize)], sizes: &TopologySizes) -> (Self, Vec<Chain>) {
        let half = f64::from(sizes.host_height) / 2.0;
        let node = |column, above, below| Node {
            column,
            above,
            below,
            sides: Default::default(),
        };
        let mut nodes: Vec<_> = columns(hosts, links).into_iter().map(|column| node(column, half, half)).collect();
        let mut chains = Vec::new();
        for &(from, to) in links {
            let ahead = nodes[from].column < nodes[to].column;
            let (left, right) = if ahead { (from, to) } else { (to, from) };
            let mut chain = vec![left];
            for column in nodes[left].column + 1..nodes[right].column {
                let label = chain.len() == 1;
                let (above, below) = if label {
                    (sizes.label_above.into(), sizes.label_below.into())
                } else {
                    (LANE, LANE)
                };
                chain.push(nodes.len());
                nodes.push(node(column, above, below));
            }
            chain.push(right);
            for pair in chain.windows(2) {
                nodes[pair[1]].sides[0].push(pair[0]);
                nodes[pair[0]].sides[1].push(pair[1]);
            }
            chains.push(Chain { nodes: chain, ahead });
        }
        let mut columns = vec![Vec::new(); nodes.iter().map(|node| node.column + 1).max().unwrap_or_default()];
        for (i, node) in nodes.iter().enumerate() {
            columns[node.column].push(i);
        }
        let y = vec![0.0; nodes.len()];
        (Self { hosts, nodes, columns, y }, chains)
    }

    fn sweeps(&self, times: usize) -> impl Iterator<Item = (usize, usize)> + use<> {
        let count = self.columns.len();
        (0..times).flat_map(move |turn| (0..count).map(move |i| (if turn % 2 == 0 { i } else { count - 1 - i }, turn % 2)))
    }

    fn sort(&mut self) {
        let mut place = vec![0.0; self.nodes.len()];
        let settle = |place: &mut [f64], column: &[usize]| {
            for (i, node) in column.iter().enumerate() {
                place[*node] = i as f64 / column.len() as f64;
            }
        };
        self.columns.iter().for_each(|column| settle(&mut place, column));
        for (column, side) in self.sweeps(TURNS) {
            let mean = |node: &usize| {
                let near = &self.nodes[*node].sides[side];
                match near.len() {
                    0 => place[*node],
                    count => near.iter().map(|other| place[*other]).sum::<f64>() / count as f64,
                }
            };
            let mut order: Vec<_> = self.columns[column].iter().map(|node| (mean(node), *node)).collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            self.columns[column] = order.into_iter().map(|(_, node)| node).collect();
            settle(&mut place, &self.columns[column]);
        }
    }

    fn room(&self, upper: usize, lower: usize) -> f64 {
        let hosts = upper < self.hosts && lower < self.hosts;
        self.nodes[upper].below + self.nodes[lower].above + if hosts { HOSTS_APART } else { APART }
    }

    fn offsets(&self, column: usize) -> Vec<f64> {
        let mut offset = 0.0;
        let nodes = &self.columns[column];
        let next = |(i, node): (usize, &usize)| {
            offset += if i > 0 { self.room(nodes[i - 1], *node) } else { 0.0 };
            offset
        };
        nodes.iter().enumerate().map(next).collect()
    }

    fn pull(&mut self) {
        struct Block {
            at: f64,
            weight: f64,
            count: usize,
        }
        let offsets: Vec<_> = (0..self.columns.len()).map(|column| self.offsets(column)).collect();
        for (nodes, offsets) in self.columns.iter().zip(&offsets) {
            nodes.iter().zip(offsets).for_each(|(node, offset)| self.y[*node] = *offset);
        }
        for (column, _) in self.sweeps(PULLS) {
            let (nodes, offsets) = (&self.columns[column], &offsets[column]);
            let mut blocks: Vec<Block> = Vec::new();
            for (node, offset) in nodes.iter().zip(offsets) {
                let (mut sum, mut weight) = (0.0, 0.0);
                for other in self.nodes[*node].sides.iter().flatten() {
                    let pull = if (*node).min(*other) < self.hosts { 1.0 } else { STRAIGHT };
                    sum += self.y[*other] * pull;
                    weight += pull;
                }
                let wanted = if weight > 0.0 { sum / weight } else { self.y[*node] };
                let mut block = Block {
                    at: wanted - offset,
                    weight: weight.max(1.0),
                    count: 1,
                };
                while let Some(before) = blocks.pop_if(|before| before.at > block.at) {
                    let weight = before.weight + block.weight;
                    block = Block {
                        at: (before.at * before.weight + block.at * block.weight) / weight,
                        weight,
                        count: before.count + block.count,
                    };
                }
                blocks.push(block);
            }
            let places = blocks.iter().flat_map(|block| std::iter::repeat_n(block.at, block.count));
            for ((node, offset), at) in nodes.iter().zip(offsets).zip(places) {
                self.y[*node] = at + offset;
            }
        }
    }

    fn free(&self, node: usize) -> (f64, f64) {
        let column = &self.columns[self.nodes[node].column];
        let i = column.iter().position(|other| *other == node).unwrap();
        let upper = i.checked_sub(1).map(|i| column[i]);
        (
            upper.map_or(f64::NEG_INFINITY, |upper| self.y[upper] + self.room(upper, node)),
            column.get(i + 1).map_or(f64::INFINITY, |lower| self.y[*lower] - self.room(node, *lower)),
        )
    }

    fn straighten(&mut self, chains: &[Chain]) {
        for Chain { nodes, .. } in chains {
            let (left, right) = (nodes[0], nodes[nodes.len() - 1]);
            for (node, other) in [(right, left), (left, right)] {
                let (low, high) = self.free(node);
                if (self.y[left] - self.y[right]).abs() <= LEVEL && (low..=high).contains(&self.y[other]) {
                    self.y[node] = self.y[other];
                }
            }
        }
        for Chain { nodes, .. } in chains {
            let (ends, inner) = ([nodes[0], nodes[nodes.len() - 1]], &nodes[1..nodes.len() - 1]);
            let free = inner.iter().map(|node| self.free(*node));
            let (low, high) = free.fold((f64::NEG_INFINITY, f64::INFINITY), |(low, high), free| (low.max(free.0), high.min(free.1)));
            if low > high {
                continue;
            }
            let mean = inner.iter().map(|node| self.y[*node]).sum::<f64>() / inner.len() as f64;
            let mut ends = ends.into_iter().map(|end| self.y[end]);
            let end = ends.find(|end| (end - mean).abs() <= STRAIGHT && (low..=high).contains(end));
            let level = end.unwrap_or(mean.clamp(low, high));
            inner.iter().for_each(|node| self.y[*node] = level);
        }
    }
}

fn curve(from: TopologyPoint, to: TopologyPoint) -> TopologyCurve {
    let pull = (to.x - from.x) * PULL;
    TopologyCurve {
        c1: TopologyPoint { x: from.x + pull, ..from },
        c2: TopologyPoint { x: to.x - pull, ..to },
        to,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn topology_plan(hosts: u32, links: Vec<TopologyEnds>, sizes: TopologySizes) -> TopologyPlan {
    if hosts == 0 {
        return TopologyPlan::default();
    }
    let hosts = hosts as usize;
    let ends: Vec<_> = links.iter().map(|link| (link.from as usize, link.to as usize)).collect();
    let (mut grid, chains) = Grid::new(hosts, &ends, &sizes);
    grid.sort();
    grid.pull();
    grid.straighten(&chains);

    let nodes = || grid.nodes.iter().zip(&grid.y);
    let top = nodes().map(|(node, y)| y - node.above).fold(f64::INFINITY, f64::min);
    let bottom = nodes().map(|(node, y)| y + node.below).fold(f64::NEG_INFINITY, f64::max);
    let left = |column: usize| {
        let host = (column / 2) as f32 * (sizes.host_width + 2.0 * sizes.gap + sizes.label_width);
        host + if column % 2 == 1 { sizes.host_width + sizes.gap } else { 0.0 }
    };
    let corner = |node: usize, above: f32| TopologyPoint {
        x: left(grid.nodes[node].column),
        y: (grid.y[node] - top - f64::from(above)).round() as f32,
    };
    let middle = |node: usize| (grid.y[node] - top).round() as f32;

    let mut arrivals = vec![[false; 2]; hosts];
    for (chain, link) in chains.iter().zip(&links) {
        arrivals[chain.nodes[0]][1] |= link.both || !chain.ahead;
        arrivals[chain.nodes[chain.nodes.len() - 1]][0] |= link.both || chain.ahead;
    }
    let line = |((chain, link), width): ((&Chain, &TopologyEnds), &f32)| {
        let (first, last) = (chain.nodes[0], chain.nodes[chain.nodes.len() - 1]);
        let point = |x, node| TopologyPoint { x, y: middle(node) };
        let (into, back) = (link.both || chain.ahead, link.both || !chain.ahead);
        let away = |arrow| if arrow { ARROW } else { DOT };
        let ends = [
            (point(left(grid.nodes[first].column) + sizes.host_width, first), first, false, back),
            (point(left(grid.nodes[last].column), last), last, true, into),
        ];
        let start = TopologyPoint {
            x: ends[0].0.x + away(back),
            ..ends[0].0
        };
        let (mut curves, mut at) = (Vec::new(), start);
        for (i, node) in chain.nodes[1..chain.nodes.len() - 1].iter().enumerate() {
            let column = grid.nodes[*node].column;
            let inset = if i == 0 { (sizes.label_width - width) / 2.0 - EDGE } else { 0.0 };
            let across = if column % 2 == 1 { sizes.label_width } else { sizes.host_width };
            let through = [left(column) + inset, left(column) + across - inset].map(|x| point(x, *node));
            curves.push(curve(at, through[0]));
            curves.push(curve(through[0], through[1]));
            at = through[1];
        }
        curves.push(curve(
            at,
            TopologyPoint {
                x: ends[1].0.x - away(into),
                ..ends[1].0
            },
        ));
        let arrows = ends.iter().filter(|(.., arrow)| *arrow);
        let dots = ends.iter().filter(|(_, host, right, arrow)| !arrow && !arrivals[*host][usize::from(!right)]);
        TopologyLine {
            start,
            curves,
            arrows: arrows.map(|(tip, _, right, _)| TopologyArrow { tip: *tip, right: *right }).collect(),
            dots: dots.map(|(at, ..)| *at).collect(),
        }
    };
    TopologyPlan {
        hosts: (0..hosts).map(|host| corner(host, sizes.host_height / 2.0)).collect(),
        labels: chains.iter().map(|chain| corner(chain.nodes[1], sizes.label_above)).collect(),
        lines: chains.iter().zip(&links).zip(&sizes.label_widths).map(line).collect(),
        width: left(grid.nodes[..hosts].iter().map(|node| node.column).max().unwrap_or_default()) + sizes.host_width,
        height: (bottom - top) as f32,
    }
}

/// The next item in a direction. To the side that is the nearest one of the next column with any, and up and down the next
/// one in the same column, so every item can be reached.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn topology_step(plan: &TopologyPlan, sizes: &TopologySizes, at: TopologyItem, step: TopologyStep) -> Option<TopologyItem> {
    let hosts = plan.hosts.iter().enumerate().map(|(i, point)| {
        let index = i as u32;
        (TopologyItem::Host { index }, point.x, point.y + sizes.host_height / 2.0)
    });
    let labels = plan.labels.iter().enumerate().map(|(i, point)| {
        let index = i as u32;
        (TopologyItem::Link { index }, point.x, point.y + sizes.label_above)
    });
    let items: Vec<_> = hosts.chain(labels).collect();
    let (_, x, y) = *items.iter().find(|(item, ..)| *item == at)?;
    let ahead = |(item, right, down): &(TopologyItem, f32, f32)| {
        let (right, down) = (right - x, down - y);
        let (along, aside) = match step {
            TopologyStep::Left => (-right, down.abs()),
            TopologyStep::Right => (right, down.abs()),
            TopologyStep::Up => (-down, right.abs()),
            TopologyStep::Down => (down, right.abs()),
        };
        let column = matches!(step, TopologyStep::Left | TopologyStep::Right) || aside == 0.0;
        (along > 0.0 && column).then_some((along, aside, *item))
    };
    let nearer = |a: &(f32, f32, TopologyItem), b: &(f32, f32, TopologyItem)| -> Ordering { a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)) };
    items.iter().filter_map(ahead).min_by(nearer).map(|(.., item)| item)
}
