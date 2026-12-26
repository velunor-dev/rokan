//! Per-host live and bucketed history. Supply strictly increasing Unix milliseconds and gap
//! flags. Windows age from the newest sample. Missing metrics contribute neither a value nor
//! a count. Shares use permille, load uses hundredths and throughput uses bytes per second.
//!
//! The first point carries a gap only when nothing came before it, never because earlier ones were cut off: the charts
//! draw zero up to a first gap. A tier keeps one bucket more than the charts can show and one that is still open.
//!
//! Prefer local points in the live overlap and local buckets wherever they exist.
//! An effective merge or clear must advance the cursor past all earlier values. For deltas,
//! `None` requires a fresh snapshot (invalid cursor or lost points). An empty delta is current.

use rokan_core::collect::Summary;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const LIVE: usize = 180;
pub(crate) const HOUR_STEP_MS: u64 = 60_000;
pub(crate) const DAY_STEP_MS: u64 = 1_800_000;
const HOUR_KEEP: u64 = 62;
const DAY_KEEP: u64 = 50;
pub(crate) const JOIN_GAP_MS: u64 = 25_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Values {
    pub gpu: Option<u16>,
    pub cpu: Option<u16>,
    pub memory: Option<u16>,
    pub swap: Option<u16>,
    pub load: Option<u32>,
    pub rx: Option<u64>,
    pub tx: Option<u64>,
    pub read: Option<u64>,
    pub written: Option<u64>,
}

impl From<&Summary> for Values {
    fn from(summary: &Summary) -> Values {
        Values {
            gpu: None,
            cpu: summary.cpu,
            memory: summary.memory,
            swap: summary.swap,
            load: summary.load,
            rx: summary.rx,
            tx: summary.tx,
            read: summary.read,
            written: summary.written,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorTier {
    #[default]
    Live,
    Hour,
    Day,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorPoint {
    pub at: u64,
    pub gap: bool,
    pub gpu: Option<u16>,
    pub cpu: Option<u16>,
    pub cpu_max: Option<u16>,
    pub memory: Option<u16>,
    pub memory_max: Option<u16>,
    pub swap: Option<u16>,
    pub swap_max: Option<u16>,
    pub load: Option<u32>,
    pub load_max: Option<u32>,
    pub rx: Option<u64>,
    pub rx_max: Option<u64>,
    pub tx: Option<u64>,
    pub tx_max: Option<u64>,
    pub read: Option<u64>,
    pub read_max: Option<u64>,
    pub written: Option<u64>,
    pub written_max: Option<u64>,
}

pub(crate) struct History {
    pub(super) instance: u64,
    cursor: u64,
    live: VecDeque<Sample>,
    hour: VecDeque<Bucket>,
    day: VecDeque<Bucket>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn monitor_bucket_width(tier: MonitorTier) -> Option<u64> {
    match tier {
        MonitorTier::Live => None,
        MonitorTier::Hour => Some(HOUR_STEP_MS),
        MonitorTier::Day => Some(DAY_STEP_MS),
    }
}

impl Default for History {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            instance: NEXT.fetch_add(1, Ordering::Relaxed),
            cursor: 0,
            live: VecDeque::new(),
            hour: VecDeque::new(),
            day: VecDeque::new(),
        }
    }
}

impl History {
    pub(super) fn live_len(&self) -> usize {
        self.live.len()
    }

    pub(super) fn live_axes(&self) -> (usize, super::MonitorAxis, super::MonitorAxis) {
        let (net, io) = super::panels::peaks(self.live.iter().map(|s| {
            let v = &s.values;
            (v.rx, v.tx, v.read, v.written)
        }));
        (self.live.len(), net, io)
    }

    pub(super) fn closed(&self, tier: MonitorTier) -> Vec<MonitorPoint> {
        let mut points = self.points(tier);
        if let Some(step) = monitor_bucket_width(tier) {
            points.pop();
            for point in &mut points {
                point.at += step;
            }
        }
        points
    }

    pub(crate) fn push(&mut self, at: u64, gap: bool, values: &Values) {
        self.cursor += 1;
        self.live.push_back(Sample {
            at,
            gap,
            values: values.clone(),
        });
        while self.live.len() > LIVE || self.live.front().is_some_and(|s| at - s.at >= LIVE as u64 * 1000) {
            self.live.pop_front();
        }
        add(&mut self.hour, at, gap, values, HOUR_STEP_MS, HOUR_KEEP);
        add(&mut self.day, at, gap, values, DAY_STEP_MS, DAY_KEEP);
    }

    pub(crate) fn clear(&mut self) {
        *self = History {
            cursor: self.cursor + 1,
            ..History::default()
        };
    }

    pub(crate) fn merged(&self, older: &[(u64, bool, Values)]) -> Option<History> {
        let mut theirs = History::default();
        for (at, gap, values) in older {
            theirs.push(*at, *gap, values);
        }
        let (first, last) = (self.live.front().map(|s| s.at), self.live.back().map(|s| s.at));
        let imported = |(at, gap, values): &(u64, bool, Values)| {
            let sample = Sample {
                at: *at,
                gap: *gap,
                values: values.clone(),
            };
            (sample, true)
        };
        let mut live: Vec<(Sample, bool)> = older.iter().filter(|p| first.is_none_or(|first| p.0 < first)).map(imported).collect();
        live.extend(self.live.iter().map(|s| (s.clone(), false)));
        live.extend(older.iter().filter(|p| last.is_some_and(|last| p.0 > last)).map(imported));
        for i in 1..live.len() {
            if live[i].1 != live[i - 1].1 && live[i].0.at - live[i - 1].0.at > JOIN_GAP_MS {
                live[i].0.gap = true;
            }
        }
        let newest = live.last().map_or(0, |(s, _)| s.at);
        live.retain(|(s, _)| newest - s.at < LIVE as u64 * 1000);
        let live = live.split_off(live.len().saturating_sub(LIVE));
        let (hour, hour_added) = union(&self.hour, &theirs.hour, HOUR_KEEP);
        let (day, day_added) = union(&self.day, &theirs.day, DAY_KEEP);
        if !(hour_added || day_added || live.iter().any(|(_, imported)| *imported)) {
            return None;
        }
        Some(History {
            instance: theirs.instance,
            cursor: self.cursor + 1 + live.len() as u64,
            live: live.into_iter().map(|(s, _)| s).collect(),
            hour,
            day,
        })
    }

    pub(crate) fn last(&self) -> Option<u64> {
        self.live.back().map(|s| s.at)
    }

    pub(crate) fn cursor(&self) -> u64 {
        self.cursor
    }

    pub(crate) fn points(&self, tier: MonitorTier) -> Vec<MonitorPoint> {
        match tier {
            MonitorTier::Live => self.live.iter().map(live_point).collect(),
            MonitorTier::Hour => self.hour.iter().map(|b| b.point(HOUR_STEP_MS)).collect(),
            MonitorTier::Day => self.day.iter().map(|b| b.point(DAY_STEP_MS)).collect(),
        }
    }

    pub(crate) fn since(&self, cursor: u64) -> Option<Vec<MonitorPoint>> {
        let first = self.cursor + 1 - self.live.len() as u64;
        (cursor <= self.cursor && first <= cursor + 1).then(|| self.live.iter().skip((cursor + 1 - first) as usize).map(live_point).collect())
    }
}

#[derive(Clone)]
struct Sample {
    at: u64,
    gap: bool,
    values: Values,
}

#[derive(Default, Clone)]
struct Bucket {
    index: u64,
    gap: bool,
    items: [Sum; 9],
}

#[derive(Default, Clone, Copy)]
struct Sum {
    total: u128,
    count: u128,
    max: u64,
}

impl Bucket {
    fn point(&self, step: u64) -> MonitorPoint {
        point(
            self.index * step,
            self.gap,
            self.items.map(|s| (s.count > 0).then(|| (((s.total + s.count / 2) / s.count) as u64, s.max))),
        )
    }
}

fn add(buckets: &mut VecDeque<Bucket>, at: u64, gap: bool, values: &Values, step: u64, keep: u64) {
    let index = at / step;
    if buckets.back().is_none_or(|b| b.index != index) {
        let gap = buckets.back().map_or(gap, |b| b.index + 1 != index);
        buckets.push_back(Bucket {
            index,
            gap,
            ..Bucket::default()
        });
    }
    if let Some(bucket) = buckets.back_mut() {
        for (sum, value) in bucket.items.iter_mut().zip(items(values)) {
            if let Some(value) = value {
                sum.total += u128::from(value);
                sum.count += 1;
                sum.max = sum.max.max(value);
            }
        }
    }
    while buckets.front().is_some_and(|b| b.index + keep <= index) {
        buckets.pop_front();
    }
}

fn union(ours: &VecDeque<Bucket>, theirs: &VecDeque<Bucket>, keep: u64) -> (VecDeque<Bucket>, bool) {
    let mut all: Vec<(&Bucket, bool)> = ours.iter().map(|b| (b, false)).collect();
    all.extend(theirs.iter().filter(|t| !ours.iter().any(|o| o.index == t.index)).map(|b| (b, true)));
    all.sort_by_key(|(b, _)| b.index);
    let newest = all.last().map_or(0, |(b, _)| b.index);
    let mut previous: Option<u64> = None;
    let mut added = false;
    let mut buckets = VecDeque::new();
    for (b, imported) in all {
        let gap = previous.map_or(b.gap, |p| p + 1 != b.index);
        previous = Some(b.index);
        if b.index + keep > newest {
            added |= imported;
            buckets.push_back(Bucket { gap, ..b.clone() });
        }
    }
    (buckets, added)
}

fn items(v: &Values) -> [Option<u64>; 9] {
    [
        v.cpu.map(u64::from),
        v.memory.map(u64::from),
        v.swap.map(u64::from),
        v.load.map(u64::from),
        v.rx,
        v.tx,
        v.read,
        v.written,
        v.gpu.map(u64::from),
    ]
}

fn live_point(s: &Sample) -> MonitorPoint {
    point(s.at, s.gap, items(&s.values).map(|v| v.map(|v| (v, v))))
}

fn point(at: u64, gap: bool, items: [Option<(u64, u64)>; 9]) -> MonitorPoint {
    let [cpu, memory, swap, load, rx, tx, read, written, gpu] = items;
    let avg = |item: Option<(u64, u64)>| item.map(|i| i.0);
    let max = |item: Option<(u64, u64)>| item.map(|i| i.1);
    MonitorPoint {
        at,
        gap,
        gpu: avg(gpu).map(|v| v as u16),
        cpu: avg(cpu).map(|v| v as u16),
        cpu_max: max(cpu).map(|v| v as u16),
        memory: avg(memory).map(|v| v as u16),
        memory_max: max(memory).map(|v| v as u16),
        swap: avg(swap).map(|v| v as u16),
        swap_max: max(swap).map(|v| v as u16),
        load: avg(load).map(|v| v as u32),
        load_max: max(load).map(|v| v as u32),
        rx: avg(rx),
        rx_max: max(rx),
        tx: avg(tx),
        tx_max: max(tx),
        read: avg(read),
        read_max: max(read),
        written: avg(written),
        written_max: max(written),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000_000;

    fn all(n: u64) -> Values {
        Values {
            gpu: None,
            cpu: Some(n as u16),
            memory: Some(n as u16 + 1),
            swap: Some(n as u16 + 2),
            load: Some(n as u32 + 3),
            rx: Some(n + 4),
            tx: Some(n + 5),
            read: Some(n + 6),
            written: Some(n + 7),
        }
    }

    fn cpu(n: u16) -> Values {
        Values {
            cpu: Some(n),
            ..Values::default()
        }
    }

    fn rx(n: Option<u64>) -> Values {
        Values { rx: n, ..Values::default() }
    }

    fn ats(points: &[MonitorPoint]) -> Vec<u64> {
        points.iter().map(|p| p.at).collect()
    }

    #[test]
    fn live_keeps_three_minutes() {
        let mut h = History::default();
        for i in 0..400 {
            h.push(T0 + i * 1000, false, &all(i));
        }
        let live = h.points(MonitorTier::Live);
        assert_eq!(live.len(), 180);
        assert_eq!(live[0].at, live[179].at - 179_000);
        for p in &live {
            assert!(p.cpu.is_some());
            assert_eq!(p.cpu_max, p.cpu);
            assert_eq!(p.memory_max, p.memory);
            assert_eq!(p.swap_max, p.swap);
            assert_eq!(p.load_max, p.load);
            assert_eq!(p.rx_max, p.rx);
            assert_eq!(p.tx_max, p.tx);
            assert_eq!(p.read_max, p.read);
            assert_eq!(p.written_max, p.written);
        }
        assert_eq!(live[179].written, Some(399 + 7));
    }

    #[test]
    fn live_is_capped_by_count_too() {
        let mut h = History::default();
        for i in 0..1000 {
            h.push(T0 + i, false, &all(i));
        }
        assert_eq!(h.points(MonitorTier::Live).len(), 180);
    }

    #[test]
    fn sparse_samples_keep_their_times() {
        let mut h = History::default();
        for i in 0..120 {
            h.push(T0 + i * 5000, false, &all(i));
        }
        let live = h.points(MonitorTier::Live);
        assert_eq!(live.len(), 36);
        assert!(live.windows(2).all(|w| w[1].at - w[0].at == 5000));
    }

    #[test]
    fn a_bucket_holds_average_and_peak() {
        let mut h = History::default();
        h.push(T0, false, &cpu(100));
        h.push(T0 + 20_000, false, &cpu(300));
        h.push(T0 + 40_000, false, &cpu(800));
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(hour.len(), 1);
        assert_eq!(hour[0].at, T0);
        assert_eq!(hour[0].cpu, Some(400));
        assert_eq!(hour[0].cpu_max, Some(800));
    }

    #[test]
    fn a_missing_item_is_left_out_of_the_average() {
        let mut h = History::default();
        h.push(T0, false, &rx(Some(10)));
        h.push(T0 + 1000, false, &rx(None));
        h.push(T0 + 2000, false, &rx(Some(21)));
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(hour[0].rx, Some(16));
        assert_eq!(hour[0].rx_max, Some(21));

        let mut h = History::default();
        for i in 0..3 {
            h.push(T0 + i * 1000, false, &cpu(5));
        }
        let hour = h.points(MonitorTier::Hour);
        assert_eq!((hour[0].rx, hour[0].rx_max), (None, None));
        assert_eq!(hour[0].cpu, Some(5));
    }

    #[test]
    fn the_open_bucket_is_the_last_point() {
        let mut h = History::default();
        for s in 0..60 {
            h.push(T0 - 60_000 + s * 1000, false, &cpu(0));
        }
        for s in 0..=30 {
            h.push(T0 + s * 1000, false, &cpu(s as u16));
        }
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(ats(&hour), [T0 - 60_000, T0]);
        assert_eq!((hour[1].cpu, hour[1].cpu_max), (Some(15), Some(30)));

        h.push(T0 + 31_000, false, &cpu(1000));
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(ats(&hour), [T0 - 60_000, T0]);
        assert_eq!((hour[1].cpu, hour[1].cpu_max), (Some(46), Some(1000)));
    }

    #[test]
    fn a_gap_leaves_no_bucket() {
        let mut h = History::default();
        for s in (0..120).chain(420..540) {
            h.push(T0 + s * 1000, s == 0, &cpu(1));
        }
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(ats(&hour), [T0, T0 + 60_000, T0 + 420_000, T0 + 480_000]);
        assert_eq!(hour.iter().map(|p| p.gap).collect::<Vec<_>>(), [true, false, true, false]);
    }

    #[test]
    fn the_hour_tier_drops_by_time() {
        let mut h = History::default();
        for s in 0..7200 {
            h.push(T0 + s * 1000, false, &cpu(1));
        }
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(hour.len(), 62);
        assert_eq!(hour[0].at / HOUR_STEP_MS, hour[61].at / HOUR_STEP_MS - 61);

        let mut h = History::default();
        for s in 0..120 {
            h.push(T0 + s * 1000, false, &cpu(1));
        }
        h.push(T0 + 120_000 + 3 * 3_600_000, false, &cpu(1));
        assert_eq!(h.points(MonitorTier::Hour).len(), 1);
    }

    #[test]
    fn the_day_tier_drops_by_time() {
        let mut h = History::default();
        for i in 0..3600 {
            h.push(T0 + i * 30_000, false, &cpu(1));
        }
        assert_eq!(h.points(MonitorTier::Day).len(), 50);

        h.push(T0 + 3600 * 30_000 + 2 * 86_400_000, false, &cpu(1));
        assert_eq!(h.points(MonitorTier::Day).len(), 1);
    }

    #[test]
    fn a_full_tier_reaches_past_the_left_edge_of_its_window() {
        for offset in [0, 17 * 60_000 + 25_000, 29 * 60_000 + 59_000] {
            let mut h = History::default();
            let end = T0 + offset + 2 * 86_400_000;
            for i in (0..=2 * 8640).rev() {
                h.push(end - i * 10_000, false, &cpu(1));
            }
            for (tier, window) in [(MonitorTier::Hour, 3_600_000), (MonitorTier::Day, 86_400_000)] {
                let points = h.closed(tier);
                assert!(points[0].at <= end - window, "{tier:?} {offset}");
                assert!(points[1].at > end - window - monitor_bucket_width(tier).unwrap(), "{tier:?} {offset}");
                assert!(!points[0].gap);
            }
        }
    }

    #[test]
    fn an_import_that_fills_the_window_does_not_start_from_zero() {
        for offset in [0, 17 * 60_000, 30 * 60_000 - 1] {
            let end = T0 + offset;
            let started = |older: &[(u64, bool, Values)]| {
                let merged = History::default().merged(older).unwrap();
                [MonitorTier::Hour, MonitorTier::Day].map(|tier| merged.points(tier)[0].gap)
            };
            let mut cut = day(end);
            assert_eq!(started(&cut), [false, true], "{offset}");
            cut[0].1 = false;
            assert_eq!(started(&cut), [false, false], "{offset}");
            let mut own = History::default();
            own.push(end + 10_000, true, &cpu(1));
            let merged = own.merged(&cut).unwrap();
            assert!(!merged.points(MonitorTier::Day)[0].gap, "{offset}");
        }
    }

    #[test]
    fn since_returns_what_came_after() {
        let mut h = History::default();
        assert_eq!(h.cursor(), 0);
        for i in 0..5 {
            h.push(T0 + i * 1000, false, &all(i));
        }
        let cursor = h.cursor();
        for i in 5..8 {
            h.push(T0 + i * 1000, false, &all(i));
        }
        let live = h.points(MonitorTier::Live);
        assert_eq!(h.since(cursor), Some(live[5..].to_vec()));
        assert_eq!(ats(&live[5..]), [T0 + 5000, T0 + 6000, T0 + 7000]);
        assert_eq!(h.since(h.cursor()), Some(vec![]));
    }

    #[test]
    fn an_old_cursor_is_unknown() {
        let mut h = History::default();
        for i in 0..5 {
            h.push(T0 + i * 1000, false, &cpu(1));
        }
        let cursor = h.cursor();
        for i in 5..405 {
            h.push(T0 + i * 1000, false, &cpu(1));
        }
        assert_eq!(h.since(cursor), None);
        assert_eq!(h.since(h.cursor() + 1), None);
    }

    #[test]
    fn clearing_forgets_points_and_cursors() {
        let mut h = History::default();
        for i in 0..5 {
            h.push(T0 + i * 1000, false, &cpu(1));
        }
        let cursor = h.cursor();
        h.clear();
        h.push(T0 - 3_600_000, true, &cpu(7));
        for tier in [MonitorTier::Live, MonitorTier::Hour, MonitorTier::Day] {
            let points = h.points(tier);
            assert_eq!(points.len(), 1);
            assert_eq!(points[0].cpu, Some(7));
        }
        assert_eq!(h.since(cursor), None);
        assert!(h.cursor() > cursor);
        assert_eq!(h.last(), Some(T0 - 3_600_000));
    }

    fn day(end: u64) -> Vec<(u64, bool, Values)> {
        (0..8640).map(|i| (end - (8639 - i) * 10_000, i == 0, cpu(i as u16 % 1000))).collect()
    }

    #[test]
    fn merging_keeps_the_live_points_and_moves_the_cursor_on() {
        let mut h = History::default();
        for i in 0..400 {
            h.push(T0 + i * 1000, i == 0, &all(i));
        }
        let (live, cursor) = (h.points(MonitorTier::Live), h.cursor());
        assert_eq!(live.len(), 180);
        let merged = h.merged(&day(live[0].at - 1000)).unwrap();
        let points = merged.points(MonitorTier::Live);
        assert_eq!(points, live);
        assert_eq!(merged.points(MonitorTier::Day).len(), 49);
        assert!(merged.cursor() > cursor);
        assert_eq!(merged.since(cursor), None);
        assert_eq!(merged.last(), h.last());
    }

    #[test]
    fn merging_into_an_empty_history_takes_everything() {
        let h = History::default();
        let older = day(T0);
        let merged = h.merged(&older).unwrap();
        assert_eq!(merged.last(), Some(T0));
        assert_eq!(merged.points(MonitorTier::Day).len(), 49);
        assert_eq!(merged.points(MonitorTier::Hour).len(), 62);
        let live = merged.points(MonitorTier::Live);
        assert_eq!(live.len(), 18);
        assert_eq!(live[0].at, T0 - 170_000);
        assert!(merged.cursor() > h.cursor());
        assert_eq!(merged.since(0), None);
    }

    #[test]
    fn a_gap_is_marked_where_the_live_points_join() {
        let mut h = History::default();
        h.push(T0, false, &cpu(1));
        h.push(T0 + 1000, false, &cpu(2));
        let joined = |older: &[(u64, bool, Values)]| {
            let merged = h.merged(older).unwrap().points(MonitorTier::Live);
            merged.iter().map(|p| (p.at, p.gap)).collect::<Vec<_>>()
        };
        assert_eq!(joined(&[(T0 - 25_000, true, cpu(9))]), [(T0 - 25_000, true), (T0, false), (T0 + 1000, false)]);
        assert_eq!(
            joined(&[(T0 - 25_001, true, cpu(9)), (T0, false, cpu(9))]),
            [(T0 - 25_001, true), (T0, true), (T0 + 1000, false)]
        );
        assert_eq!(
            joined(&[(T0 + 500, false, cpu(9)), (T0 + 26_000, false, cpu(9)), (T0 + 27_000, false, cpu(9))]),
            [(T0, false), (T0 + 1000, false), (T0 + 26_000, false), (T0 + 27_000, false)]
        );
        assert_eq!(joined(&[(T0 + 26_001, false, cpu(9))]), [(T0, false), (T0 + 1000, false), (T0 + 26_001, true)]);
    }

    #[test]
    fn a_partial_import_keeps_the_local_buckets_it_does_not_cover() {
        const HOUR: u64 = 3_600_000;
        let mut h = History::default();
        for i in 0..30 {
            h.push(T0 + 4 * HOUR + i * 60_000, i == 0, &cpu(100 + i as u16));
        }
        let (hour, day) = (h.points(MonitorTier::Hour), h.points(MonitorTier::Day));
        let older: Vec<_> = (0..30).map(|i| (T0 + 3 * HOUR + 1_800_000 + i * 60_000, i == 0, cpu(900))).collect();
        let merged = h.merged(&older).unwrap();
        let merged_hour = merged.points(MonitorTier::Hour);
        assert_eq!(merged_hour.len(), 60);
        assert!(merged_hour[..30].iter().all(|p| p.cpu == Some(900)), "{merged_hour:?}");
        let mut expected = hour.clone();
        expected[0].gap = false;
        assert_eq!(merged_hour[30..], expected[..]);
        let merged_day = merged.points(MonitorTier::Day);
        assert_eq!(merged_day.len(), 2);
        assert_eq!(merged_day[0].cpu, Some(900));
        let mut expected = day[0].clone();
        expected.gap = false;
        assert_eq!(merged_day[1], expected);
        assert_eq!(ats(&merged.points(MonitorTier::Live)), ats(&h.points(MonitorTier::Live)));
        assert_eq!(merged.last(), h.last());
    }

    #[test]
    fn local_buckets_win_where_both_have_one() {
        let mut h = History::default();
        for i in 0..6 {
            h.push(T0 + i * 10_000, i == 0, &cpu(100));
        }
        let merged = h.merged(&[(T0 - 60_000, true, cpu(900)), (T0 + 25_000, false, cpu(900))]).unwrap();
        let hour: Vec<_> = merged.points(MonitorTier::Hour).iter().map(|p| (p.at, p.cpu, p.cpu_max)).collect();
        assert_eq!(hour, [(T0 - 60_000, Some(900), Some(900)), (T0, Some(100), Some(100))]);
        let live: Vec<_> = merged.points(MonitorTier::Live).iter().map(|p| (p.at, p.cpu)).collect();
        assert_eq!(live[0], (T0 - 60_000, Some(900)));
        assert_eq!(live.len(), 7);
    }

    #[test]
    fn a_merge_that_adds_nothing_keeps_the_cursor() {
        let mut h = History::default();
        for i in 0..400 {
            h.push(T0 + i * 1000, i == 0, &cpu(1));
        }
        let inside: Vec<_> = [50, 150, 151, 399].map(|s| (T0 + s * 1000, false, cpu(9))).into();
        assert!(h.merged(&inside).is_none());
        assert!(h.merged(&[]).is_none());
        assert!(History::default().merged(&[]).is_none());
    }

    #[test]
    fn averages_do_not_overflow() {
        let mut h = History::default();
        for s in 0..60 {
            let values = Values {
                rx: Some(u64::MAX / 2 + s % 2 * 2),
                tx: Some(u64::MAX),
                ..Values::default()
            };
            h.push(T0 + s * 1000, false, &values);
        }
        let hour = h.points(MonitorTier::Hour);
        assert_eq!(hour.len(), 1);
        assert_eq!((hour[0].rx, hour[0].rx_max), (Some(u64::MAX / 2 + 1), Some(u64::MAX / 2 + 2)));
        assert_eq!((hour[0].tx, hour[0].tx_max), (Some(u64::MAX), Some(u64::MAX)));
    }
}
