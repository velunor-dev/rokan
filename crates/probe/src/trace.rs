//! A round has a fixed time origin so fractional intervals never accumulate drift.
//! Keep the first sweep open until its last outstanding probe has expired.
//! Without a token it waits, so that no hop is left out.
//!
//! A TCP shot needs a token unless this row or one behind it is known not to
//! reach the target. A shot that cannot be ruled out as a connection keeps its
//! token, or is charged for one it never took. This includes the shots removed
//! when a nearer row turns out to be the end. A lost shot of a known end
//! proves nothing about its row.
//!
//! Every connection has another source port and may take a path that is one hop
//! longer, so the exact TTL of the last row would show loss that is not there.
//! For the same reason a row counts anew from the moment it is the end.
//! shortcut: once the end is known its row is sent with the largest TTL, so a
//! path that grows during a run goes unnoticed; needed when runs outlive the
//! ten minutes or must show route changes.
use crate::budget::{Budget, Key};
use rokan_collect::route::{FARTHEST, HOP_ADDRESSES, RouteEnd, RouteHop, RouteReport};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_millis(100);
#[derive(Clone, Copy)]
pub(crate) struct Shot {
    pub ttl: u8,
    pub seq: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Hop,
    Arrived,
    Refused,
    Blocked,
}

#[derive(Default)]
struct Stats {
    addresses: HashMap<IpAddr, u32>,
    received: u32,
    lost: u32,
    last: Option<u32>,
    min: u32,
    max: u32,
    total: u64,
    variation: u64,
}

impl Stats {
    fn add(&mut self, from: IpAddr, time: u32) {
        *self.addresses.entry(from).or_default() += 1;
        self.received += 1;
        self.total += u64::from(time);
        if let Some(prev) = self.last.replace(time) {
            self.variation += u64::from(prev.abs_diff(time));
            self.min = self.min.min(time);
        } else {
            self.min = time;
        }
        self.max = self.max.max(time);
    }
    fn hop(&self, ttl: u8) -> RouteHop {
        let mut addresses: Vec<_> = self.addresses.iter().map(|(ip, n)| (*ip, *n)).collect();
        addresses.sort_unstable_by_key(|(ip, n)| (std::cmp::Reverse(*n), *ip));
        addresses.truncate(HOP_ADDRESSES);
        let mean = |sum: u64, n: u32| ((sum + u64::from(n) / 2) / u64::from(n)) as u32;
        RouteHop {
            ttl,
            addresses,
            received: self.received,
            lost: self.lost,
            last: self.last,
            average: self.last.map(|_| mean(self.total, self.received)),
            min: self.last.map(|_| self.min),
            max: self.last.map(|_| self.max),
            jitter: (self.received > 1).then(|| mean(self.variation, self.received - 1)),
        }
    }
}

struct Waiting {
    row: u8,
    seq: u16,
    sent: Instant,
    token: bool,
}

pub(crate) struct Trace<'a> {
    target: IpAddr,
    tcp: Option<(Key, &'a Mutex<Budget>)>,
    patience: Duration,
    pub stop: Instant,
    round: Instant,
    next: u8,
    width: u8,
    short: u8,
    seq: u16,
    end: RouteEnd,
    pending: Vec<Waiting>,
    stats: Vec<Stats>,
}

impl<'a> Trace<'a> {
    pub fn new(target: IpAddr, tcp: Option<(Key, &'a Mutex<Budget>)>, now: Instant) -> Self {
        Self {
            target,
            tcp,
            patience: Duration::from_secs(if tcp.is_some() { 1 } else { 2 }),
            stop: now + Duration::from_secs(600),
            round: now,
            next: 1,
            width: FARTHEST,
            short: 0,
            seq: 0,
            end: RouteEnd::Searching,
            pending: Vec::new(),
            stats: Vec::new(),
        }
    }
    fn silent_width(&self) -> u8 {
        let last = self.stats.iter().rposition(|s| s.received > 0).map_or(0, |i| i + 1);
        FARTHEST.min(last as u8 + 5)
    }
    fn send_at(&self) -> Instant {
        if self.end == RouteEnd::Searching {
            if self.next > FARTHEST {
                return self.stop;
            }
            self.round + STEP * u32::from(self.next - 1)
        } else {
            self.round + Duration::from_secs(u64::from(self.next - 1)) / u32::from(self.width)
        }
    }
    pub fn wake(&self) -> Instant {
        let send = if self.end == RouteEnd::Searching && self.next > FARTHEST && self.pending.is_empty() {
            self.round
        } else {
            self.send_at()
        };
        self.pending.iter().map(|s| s.sent + self.patience).fold(send.min(self.stop), Instant::min)
    }
    pub fn expire(&mut self, now: Instant) {
        while let Some(i) = self.pending.iter().position(|s| now >= s.sent + self.patience) {
            let shot = self.pending.swap_remove(i);
            self.stats[shot.row as usize - 1].lost += 1;
            self.missed(&shot);
        }
    }
    fn missed(&mut self, shot: &Waiting) {
        if !self.end.arrived() || shot.row < self.width {
            self.short = self.short.max(shot.row);
        }
        if let Some((key, budget)) = self.tcp
            && shot.token
        {
            budget.lock().unwrap().refund(key, shot.sent);
        }
    }
    fn charge(&self, shot: &Waiting, at: Instant) {
        if let Some((key, budget)) = self.tcp
            && !shot.token
        {
            budget.lock().unwrap().charge(key, at);
        }
    }
    pub fn due(&mut self, now: Instant) -> Option<Shot> {
        if now >= self.stop {
            return None;
        }
        if self.end == RouteEnd::Searching && self.next > FARTHEST && self.pending.is_empty() {
            self.end = RouteEnd::Silent;
            self.width = self.silent_width();
            self.round = now;
            self.next = 1;
        }
        if now < self.send_at() {
            return None;
        }
        self.round += now - self.send_at();
        if self.next > self.width {
            self.round = (self.round + Duration::from_secs(1)).max(now);
            self.next = 1;
            if self.end == RouteEnd::Silent {
                self.width = self.silent_width();
            }
        }
        let row = self.next;
        let token = row > self.short && self.tcp.is_some();
        if let Some((key, budget)) = self.tcp
            && token
            && !budget.lock().unwrap().reserve(key, now)
        {
            if self.end == RouteEnd::Searching {
                self.round += STEP;
            } else {
                self.next += 1;
            }
            return None;
        }
        self.seq += 1;
        self.next += 1;
        if self.stats.len() < row as usize {
            self.stats.push(Stats::default());
        }
        self.pending.push(Waiting {
            row,
            seq: self.seq,
            sent: now,
            token,
        });
        Some(Shot {
            ttl: if self.is_end(row) { FARTHEST } else { row },
            seq: self.seq,
        })
    }
    fn is_end(&self, row: u8) -> bool {
        row == self.width && (self.end.arrived() || self.end == RouteEnd::Blocked)
    }
    pub fn pending(&self, seq: u16) -> bool {
        self.pending.iter().any(|s| s.seq == seq)
    }
    pub fn skip(&mut self, seq: u16) {
        self.pending.retain(|s| s.seq != seq);
    }
    pub fn answer(&mut self, seq: u16, from: IpAddr, what: Answer, at: Instant) {
        let Some(i) = self.pending.iter().position(|s| s.seq == seq) else {
            return;
        };
        let shot = self.pending.swap_remove(i);
        let row = shot.row;
        if matches!(what, Answer::Arrived | Answer::Refused) {
            self.charge(&shot, at);
            self.short = self.short.min(row - 1);
        } else {
            self.missed(&shot);
        }
        let delay = at - shot.sent;
        if delay >= self.patience {
            self.stats[row as usize - 1].lost += 1;
            return;
        }
        if what != Answer::Hop && !self.is_end(row) {
            self.stats.truncate(row as usize - 1);
            self.stats.push(Stats::default());
            let behind: Vec<_> = self.pending.extract_if(.., |s| s.row >= row).collect();
            for shot in &behind {
                self.charge(shot, at);
            }
        }
        self.stats[row as usize - 1].add(from, delay.as_micros() as u32);
        let end = match what {
            Answer::Hop => return,
            Answer::Arrived => RouteEnd::Reached,
            Answer::Refused => RouteEnd::Refused,
            Answer::Blocked => RouteEnd::Blocked,
        };
        if self.end == RouteEnd::Searching {
            self.round = (self.round + Duration::from_secs(1)).max(at);
            self.next = 1;
        } else if self.next > row {
            self.next = row + 1;
        }
        self.width = row;
        self.end = end;
    }
    pub fn report(&self) -> RouteReport {
        RouteReport {
            target: self.target,
            end: self.end,
            hops: self.stats.iter().take(self.width.into()).enumerate().map(|(i, s)| s.hop(i as u8 + 1)).collect(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rokan_collect::route::*;
    use std::net::IpAddr;
    use std::time::{Duration, Instant};

    fn ip(n: u8) -> IpAddr {
        [192, 0, 2, n].into()
    }
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn start() -> (Trace<'static>, Instant) {
        let t = Instant::now();
        (Trace::new(ip(3), None, t), t)
    }
    fn next(r: &mut Trace) -> (Shot, Instant) {
        loop {
            let now = r.wake();
            r.expire(now);
            if let Some(s) = r.due(now) {
                return (s, now);
            }
        }
    }
    fn three() -> (Trace<'static>, Instant) {
        let (mut r, t) = start();
        for ttl in 1..=3 {
            let now = t + ms((ttl - 1) as u64 * 100);
            let s = r.due(now).unwrap();
            assert_eq!(s.ttl, ttl);
            assert!(r.due(now + ms(49)).is_none());
            r.answer(s.seq, ip(ttl), if ttl == 3 { Answer::Arrived } else { Answer::Hop }, now + ms(50));
        }
        (r, t)
    }
    #[test]
    fn first_round_adds_a_hop_every_100_ms_until_the_end_answers() {
        let (mut r, t) = three();
        assert!(r.due(t + ms(300)).is_none());
        assert_eq!(r.report().hops.len(), 3);
        assert_eq!(r.report().end, RouteEnd::Reached);
    }
    #[test]
    fn later_rounds_cover_the_path_once_a_second() {
        let (mut r, t) = three();
        for i in 0..6 {
            assert_eq!(r.wake(), t + ms(1000) + Duration::from_secs(i) / 3);
            let (s, now) = next(&mut r);
            let end = i % 3 == 2;
            assert_eq!(s.ttl, if end { 30 } else { (i % 3 + 1) as u8 });
            r.answer(s.seq, ip((i % 3 + 1) as u8), if end { Answer::Arrived } else { Answer::Hop }, now);
        }
    }
    #[test]
    fn silent_end_is_probed_five_past_the_last_answer() {
        let (mut r, t) = start();
        for i in 1..=30 {
            let now = t + ms((i - 1) * 100);
            let s = r.due(now).unwrap();
            if matches!(i, 1 | 4) {
                r.answer(s.seq, ip(s.ttl), Answer::Hop, now);
            }
        }
        assert_eq!(r.report().end, RouteEnd::Searching);
        for ttl in 1..=10 {
            let (s, _) = next(&mut r);
            assert_eq!(s.ttl, (ttl - 1) % 9 + 1);
            assert_eq!(r.report().end, RouteEnd::Silent);
        }
    }
    #[test]
    fn late_answer_stays_lost() {
        for (delay, counts) in [(1999, (1, 0)), (2001, (0, 1))] {
            let (mut r, t) = start();
            let s = r.due(t).unwrap();
            let hop = |r: &Trace| {
                let h = &r.report().hops[0];
                (h.received, h.lost)
            };
            assert_eq!(hop(&r), (0, 0));
            r.answer(s.seq, ip(1), Answer::Hop, t + ms(delay));
            assert_eq!(hop(&r), counts);
        }
    }
    #[test]
    fn foreign_answers_are_ignored() {
        let (mut r, t) = start();
        let s = r.due(t).unwrap();
        r.answer(s.seq, ip(1), Answer::Hop, t + ms(1));
        let report = r.report();
        for seq in [s.seq, 99] {
            r.answer(seq, ip(2), Answer::Arrived, t + ms(2));
        }
        assert_eq!(r.report(), report);
    }
    fn samples(values: &[(u8, u64)]) -> RouteHop {
        let (mut r, t) = start();
        for (i, &(a, d)) in values.iter().enumerate() {
            let now = t + ms(i as u64 * 1000);
            let s = r.due(now).unwrap();
            r.answer(s.seq, ip(a), Answer::Arrived, now + ms(d));
        }
        r.report().hops.remove(0)
    }
    #[test]
    fn statistics() {
        let h = samples(&[(1, 10), (1, 14), (1, 11)]);
        assert_eq!([h.last, h.average, h.min, h.max, h.jitter], [11000, 11667, 10000, 14000, 3500].map(Some));
    }
    #[test]
    fn several_addresses_on_one_hop() {
        let values: Vec<_> = (1..=5).flat_map(|n| std::iter::repeat_n((n, 1), n as usize)).collect();
        assert_eq!(samples(&values).addresses, [5, 4, 3, 2].map(|n| (ip(n), n.into())));
    }
    #[test]
    fn nearer_end_forgets_the_hops_behind_it() {
        let (mut r, _) = three();
        let shots: Vec<_> = (0..3).map(|_| next(&mut r)).collect();
        r.answer(shots[0].0.seq, ip(1), Answer::Hop, shots[2].1);
        r.answer(shots[1].0.seq, ip(3), Answer::Arrived, shots[2].1);
        assert!(!r.pending(shots[2].0.seq));
        assert_eq!(r.report().hops.len(), 2);
        assert_eq!([next(&mut r).0.ttl, next(&mut r).0.ttl], [1, 30]);
    }
    #[test]
    fn row_counts_from_the_moment_it_is_the_end() {
        let (mut r, _) = three();
        let old = [next(&mut r), next(&mut r)][1].0.seq;
        let (new, now) = loop {
            let (s, now) = next(&mut r);
            if s.ttl == 2 {
                break (s, now);
            }
        };
        assert!(r.pending(old));
        r.answer(new.seq, ip(3), Answer::Arrived, now);
        r.expire(now + ms(1500));
        let end = &r.report().hops[1];
        assert_eq!((&end.addresses[..], end.received, end.lost), (&[(ip(3), 1)][..], 1, 0));
    }
    #[test]
    fn lost_shot_of_a_known_end_does_not_make_the_next_one_free() {
        let budget = Mutex::default();
        let t = Instant::now();
        let key = (ip(3), 22);
        let mut r = Trace::new(ip(3), Some((key, &budget)), t);
        let s = r.due(t).unwrap();
        r.answer(s.seq, ip(3), Answer::Arrived, t);
        let (s, now) = next(&mut r);
        r.expire(now + ms(1000));
        assert!(!r.pending(s.seq));
        while budget.lock().unwrap().reserve(key, now + ms(1000)) {}
        assert!(r.due(now + ms(1000)).is_none());
    }
    #[test]
    fn router_answering_on_the_last_row_does_not_move_the_end() {
        let (mut r, _) = three();
        for _ in 0..3 {
            let (s, now) = next(&mut r);
            r.answer(s.seq, ip(9), Answer::Hop, now);
        }
        let report = r.report();
        assert_eq!((report.end, report.hops.len(), report.hops[2].received), (RouteEnd::Reached, 3, 2));
        assert_eq!(next(&mut r).0.ttl, 1);
    }
    #[test]
    fn closed_port_is_the_end_too() {
        let budget = Mutex::default();
        let t = Instant::now();
        let mut r = Trace::new(ip(3), Some(((ip(3), 22), &budget)), t);
        for what in [Answer::Refused, Answer::Refused, Answer::Arrived] {
            let (s, now) = next(&mut r);
            r.answer(s.seq, ip(3), what, now);
            let end = if what == Answer::Refused { RouteEnd::Refused } else { RouteEnd::Reached };
            assert_eq!((r.report().end, r.report().hops.len()), (end, 1));
        }
        assert_eq!(r.report().hops[0].received, 3);
        let (s, now) = next(&mut r);
        assert_eq!(s.ttl, 30);
        r.expire(now + ms(1000));
        assert_eq!(r.short, 0);
    }
    #[test]
    fn router_that_refuses_ends_the_path() {
        let (mut r, t) = start();
        let s = r.due(t).unwrap();
        r.answer(s.seq, ip(1), Answer::Blocked, t + ms(1));
        assert_eq!(r.report().end, RouteEnd::Blocked);
        assert_eq!(next(&mut r).0.ttl, 30);
    }
    #[test]
    fn run_ends_after_ten_minutes() {
        let (mut r, t) = start();
        assert!(r.due(t + ms(599999)).is_some());
        assert!(r.due(t + ms(600000)).is_none());
        assert_eq!(r.wake(), t + ms(600000));
    }
    #[test]
    fn refused_addresses() {
        for target in ["0.0.0.0", "224.0.0.1", "255.255.255.255", "::", "ff02::1", "::ffff:10.0.0.1"] {
            let expected = if target.starts_with("::ffff") {
                Ok(Some(IpAddr::from([10, 0, 0, 1])))
            } else {
                Err(RouteFault::Address)
            };
            assert_eq!(
                crate::resolve(
                    &RouteRequest {
                        target: target.into(),
                        method: RouteMethod::Icmp,
                        family: None
                    },
                    |_| unreachable!("an address needs no lookup"),
                    &mut |_| unreachable!("an address needs no wait")
                ),
                expected
            );
        }
    }
}
