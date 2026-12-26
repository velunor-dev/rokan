//! The sizes are those of the boards.

use super::layout::*;
use TopologyItem::{Host, Link};
use TopologyStep::{Down, Left, Right, Up};
use std::collections::HashSet;

fn sizes(links: usize) -> TopologySizes {
    TopologySizes {
        host_width: 160.0,
        host_height: 52.0,
        label_width: 112.0,
        label_above: 11.0,
        label_below: 28.0,
        gap: 42.0,
        label_widths: vec![80.0; links],
    }
}

fn link(from: u32, to: u32) -> TopologyEnds {
    TopologyEnds { from, to, both: false }
}

fn both(from: u32, to: u32) -> TopologyEnds {
    TopologyEnds { from, to, both: true }
}

fn plan(hosts: u32, links: &[TopologyEnds]) -> TopologyPlan {
    topology_plan(hosts, links.to_vec(), sizes(links.len()))
}

fn columns(plan: &TopologyPlan) -> Vec<Vec<usize>> {
    let mut hosts: Vec<_> = plan.hosts.iter().enumerate().collect();
    hosts.sort_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.1.y.total_cmp(&b.1.y)));
    let same = hosts.chunk_by(|a, b| a.1.x == b.1.x);
    same.map(|column| column.iter().map(|(i, _)| *i).collect()).collect()
}

fn points(line: &TopologyLine) -> Vec<TopologyPoint> {
    let curves = line.curves.iter().flat_map(|curve| [curve.c1, curve.c2, curve.to]);
    let marks = line.arrows.iter().map(|arrow| arrow.tip).chain(line.dots.iter().copied());
    [line.start].into_iter().chain(curves).chain(marks).collect()
}

#[test]
fn a_chain_goes_from_left_to_right() {
    let plan = plan(3, &[link(2, 0), link(0, 1)]);
    assert_eq!(columns(&plan), [[2], [0], [1]]);
    assert!(plan.hosts.iter().all(|host| host.y == 0.0), "{:?}", plan.hosts);
    let line = &plan.lines[0];
    let right = plan.hosts[2].x + 160.0;
    assert_eq!((line.start.x, line.start.y), (right + 4.0, 26.0));
    assert_eq!(line.dots, [TopologyPoint { x: right, y: 26.0 }]);
    let tip = TopologyPoint { x: plan.hosts[0].x, y: 26.0 };
    assert_eq!(line.arrows, [TopologyArrow { tip, right: true }]);
    assert_eq!(line.curves.last().unwrap().to.x, tip.x - 8.0);
    assert_eq!((plan.labels[0].x, plan.labels[0].y), (right + 42.0, 15.0));
    assert_eq!((plan.width, plan.height), (3.0 * 160.0 + 2.0 * (112.0 + 2.0 * 42.0), 54.0));
}

#[test]
fn a_fan_and_a_funnel_keep_their_order() {
    let plan = plan(5, &[link(0, 1), link(0, 2), link(0, 3), link(1, 4), link(2, 4), link(3, 4)]);
    assert_eq!(columns(&plan), [vec![0], vec![1, 2, 3], vec![4]]);
    let middle = plan.hosts[2].y;
    assert_eq!((plan.hosts[0].y, plan.hosts[4].y), (middle, middle));
}

#[test]
fn a_target_stands_beside_its_last_entry() {
    let plan = plan(5, &[link(0, 1), link(1, 2), link(2, 3), link(0, 4)]);
    assert_eq!(plan.hosts[4].x, plan.hosts[1].x);
}

#[test]
fn a_cycle_starts_with_the_first_host() {
    let plan = plan(3, &[link(0, 1), link(1, 2), link(2, 0)]);
    assert_eq!(columns(&plan), [[0], [1], [2]]);
    let back = &plan.lines[2];
    let first = plan.hosts[0];
    let tip = TopologyPoint {
        x: first.x + 160.0,
        y: first.y + 26.0,
    };
    assert_eq!(back.arrows, [TopologyArrow { tip, right: false }]);
    assert_eq!(back.start.x, tip.x + 8.0);
    let dots: Vec<_> = plan.lines.iter().map(|line| line.dots.len()).collect();
    assert_eq!(dots, [0, 1, 0], "there is none where an arrow arrives");
}

#[test]
fn both_directions_have_two_arrows_and_no_dot() {
    let plan = plan(3, &[both(0, 1), link(0, 2)]);
    assert_eq!(plan.lines[0].arrows.iter().map(|arrow| arrow.right).collect::<Vec<_>>(), [false, true]);
    assert!(plan.lines.iter().all(|line| line.dots.is_empty()));
}

#[test]
fn two_kinds_between_a_pair_have_two_labels() {
    for second in [link(0, 1), link(1, 0)] {
        let plan = plan(2, &[link(0, 1), second]);
        let [first, second] = [plan.labels[0], plan.labels[1]];
        assert_eq!(first.x, second.x);
        assert!((first.y - second.y).abs() >= 39.0, "{first:?} {second:?}");
    }
}

#[test]
fn long_lines_run_straight() {
    let plan = plan(5, &[link(0, 1), link(1, 2), link(2, 3), link(0, 3), link(4, 3)]);
    let line = &plan.lines[3];
    let inner = &line.curves[..line.curves.len() - 1];
    assert_eq!(inner.len(), 10);
    assert!(inner.iter().all(|curve| curve.to.y == inner[0].to.y), "{inner:?}");
}

#[test]
fn nothing_gives_nothing() {
    assert_eq!(plan(0, &[]), TopologyPlan::default());
}

#[test]
fn the_keys_reach_everything() {
    let links = [link(0, 1), link(0, 2), link(1, 3), link(2, 3), link(0, 3)];
    let (plan, sizes) = (plan(4, &links), sizes(links.len()));
    let step = |at, step| topology_step(&plan, &sizes, at, step);
    let host = |index| Host { index };
    assert_eq!([step(host(0), Left), step(host(0), Up), step(host(3), Right)], [None; 3]);
    assert_eq!((step(host(1), Down), step(host(2), Up)), (Some(host(2)), Some(host(1))));
    let label = step(host(1), Right).unwrap();
    assert_eq!((label, step(label, Right)), (Link { index: 2 }, Some(host(3))));
    let (mut seen, mut next) = (HashSet::new(), vec![host(0)]);
    while let Some(at) = next.pop() {
        if seen.insert(format!("{at:?}")) {
            next.extend([Left, Right, Up, Down].into_iter().filter_map(|way| step(at, way)));
        }
    }
    assert_eq!(seen.len(), 4 + links.len());
}

struct Graphs(u64);

impl Graphs {
    fn below(&mut self, end: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % end
    }

    fn next(&mut self) -> (u32, Vec<TopologyEnds>, TopologySizes) {
        let hosts = 2 + self.below(19) as u32;
        let (mut links, mut kinds) = (Vec::new(), HashSet::new());
        for _ in 0..=self.below(30) {
            let (from, to) = (self.below(hosts.into()) as u32, self.below(hosts.into()) as u32);
            if from != to && kinds.insert((from.min(to), from.max(to), self.below(2))) {
                let both = self.below(5) == 0;
                links.push(TopologyEnds { from, to, both });
            }
        }
        let label_width = 112.0 + self.below(120) as f32;
        let label_widths = links.iter().map(|_| 60.0 + self.below(label_width as u64 - 60) as f32).collect();
        let sizes = TopologySizes {
            label_width,
            label_widths,
            ..sizes(0)
        };
        (hosts, links, sizes)
    }
}

#[test]
fn nothing_overlaps() {
    let mut graphs = Graphs(7);
    for round in 0..200 {
        let (hosts, links, sizes) = graphs.next();
        let plan = topology_plan(hosts, links.clone(), sizes.clone());
        assert_eq!(
            (plan.hosts.len(), plan.labels.len(), plan.lines.len()),
            (hosts as usize, links.len(), links.len())
        );
        let cards = plan.hosts.iter().map(|at| (at.x, at.y, sizes.host_width, sizes.host_height));
        let labels = plan
            .labels
            .iter()
            .map(|at| (at.x, at.y, sizes.label_width, sizes.label_above + sizes.label_below));
        let boxes: Vec<_> = cards.chain(labels).collect();
        for (i, a) in boxes.iter().enumerate() {
            assert!(
                a.0 >= 0.0 && a.1 >= 0.0 && a.0 + a.2 <= plan.width && a.1 + a.3 <= plan.height + 1.0,
                "{round}: {a:?}"
            );
            for b in &boxes[..i] {
                let apart = a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                assert!(apart, "{round}: {a:?} {b:?} {links:?}");
            }
        }
        let inside = |point: &TopologyPoint| (0.0..=plan.width).contains(&point.x) && (0.0..=plan.height).contains(&point.y);
        assert!(plan.lines.iter().flat_map(points).all(|point| inside(&point)), "{round}: {:?}", plan.lines);
    }
}

#[test]
fn the_same_data_gives_the_same_plan() {
    let mut graphs = Graphs(11);
    for _ in 0..20 {
        let (hosts, links, sizes) = graphs.next();
        assert_eq!(topology_plan(hosts, links.clone(), sizes.clone()), topology_plan(hosts, links, sizes));
    }
}
