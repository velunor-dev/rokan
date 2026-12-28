//! Probes many endpoints from one thread, each once per interval, and only the
//! endpoint itself: an answer from a router on the way is a loss.
//!
//! Every endpoint has a fixed place in the interval, taken from multiples of
//! the golden ratio, so any number of them stay apart and none has to move when
//! another one comes or goes. A thread that was held up leaves out what it
//! missed instead of sending it at once. When it wakes far too late, because the
//! machine was paused, nobody can tell what became of the probes in flight:
//! they are dropped and count neither as received nor as lost.
//!
//! TCP takes its connections from the budget of the route test, under the same
//! rules: what never connected gives its token back. A probe without a token is
//! left out and counts neither as received nor as lost.
//!
//! `ping` is for a caller who wants one answer now: it has no schedule, asks all
//! addresses at once and does not say why one of them gave no answer.
//!
//! A failed send is a fault of its endpoint. A failure while waiting is one of
//! all that wait, because they share the sockets.
use crate::{
    Reply, Sockets,
    budget::{self, Budget, Key},
    trace::{Answer, Shot},
};
use rokan_collect::route::{RouteFault, RouteMethod};
use std::{
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

const TTL: u8 = 64;
const GOLDEN: u32 = 2_654_435_769;
const LATE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub key: u64,
    pub address: IpAddr,
    pub method: RouteMethod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Received(Duration),
    Lost,
    Fault(RouteFault),
}

pub(crate) trait Wire {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn send(&mut self, ip: IpAddr, method: RouteMethod, shot: Shot) -> Result<(), RouteFault>;
    /// False when there is no room for another probe.
    fn shoot(&mut self, ip: IpAddr, method: RouteMethod, shot: Shot) -> Result<bool, RouteFault> {
        self.send(ip, method, shot).map(|()| true)
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault>;
    fn retain(&mut self, keep: impl Fn(u16) -> bool);
}

pub struct Pinger {
    schedule: Schedule<'static>,
    sockets: Sockets,
}

impl Default for Pinger {
    fn default() -> Self {
        Self::new()
    }
}

impl Pinger {
    pub fn new() -> Self {
        Self {
            schedule: Schedule::new(budget::shared(), Instant::now()),
            sockets: Sockets::new(),
        }
    }
    /// Endpoints equal to earlier ones keep their schedule and what is in flight.
    pub fn set(&mut self, endpoints: Vec<Endpoint>) {
        if endpoints.is_empty() {
            self.sockets = Sockets::new();
        }
        self.schedule.set(endpoints, Instant::now());
    }
    /// Sends what is due and waits at most `wait` for answers.
    pub fn poll(&mut self, wait: Duration) -> Vec<(u64, Outcome)> {
        self.schedule.poll(&mut self.sockets, wait)
    }
}

/// Sends one echo request to each address and waits at most `wait` for all answers.
pub fn ping(addresses: &[IpAddr], wait: Duration) -> Vec<Option<Duration>> {
    once(&mut Sockets::new(), addresses, wait)
}

fn once(wire: &mut impl Wire, addresses: &[IpAddr], wait: Duration) -> Vec<Option<Duration>> {
    let end = wire.now() + wait;
    let mut flight: Vec<_> = (0..)
        .zip(addresses)
        .map(|(seq, address)| {
            let sent = wire.now();
            wire.send(*address, RouteMethod::Icmp, Shot { ttl: TTL, seq }).is_ok().then_some(sent)
        })
        .collect();
    let mut delays = vec![None; addresses.len()];
    while flight.iter().any(Option::is_some) && wire.now() < end {
        let Ok(replies) = wire.wait(end - wire.now()) else { break };
        for (seq, _, answer, at) in replies {
            if let Some(sent) = flight[usize::from(seq)].take()
                && answer == Answer::Arrived
            {
                delays[usize::from(seq)] = Some(at - sent);
            }
        }
    }
    delays
}

struct Lane {
    endpoint: Endpoint,
    next: Instant,
    flight: Option<(u16, Instant)>,
}

impl Lane {
    fn tcp(&self) -> Option<Key> {
        match self.endpoint.method {
            RouteMethod::Icmp => None,
            RouteMethod::Tcp { port } => Some((self.endpoint.address, port)),
        }
    }
    fn patience(&self) -> Duration {
        Duration::from_secs(if self.tcp().is_some() { 1 } else { 2 })
    }
    fn refund(&self, budget: &Mutex<Budget>, sent: Instant) {
        if let Some(key) = self.tcp() {
            budget.lock().unwrap().refund(key, sent);
        }
    }
}

struct Schedule<'a> {
    budget: &'a Mutex<Budget>,
    start: Instant,
    place: u32,
    seq: u16,
    lanes: Vec<Lane>,
}

fn period(method: RouteMethod) -> Duration {
    Duration::from_secs(if method == RouteMethod::Icmp { 5 } else { 15 })
}

fn following(at: Instant, now: Instant, period: Duration) -> Instant {
    if at > now {
        return at;
    }
    at + period * ((now - at).as_nanos() / period.as_nanos() + 1) as u32
}

impl<'a> Schedule<'a> {
    fn new(budget: &'a Mutex<Budget>, start: Instant) -> Self {
        Self {
            budget,
            start,
            place: 0,
            seq: 0,
            lanes: Vec::new(),
        }
    }
    fn set(&mut self, endpoints: Vec<Endpoint>, now: Instant) {
        let mut old = std::mem::take(&mut self.lanes);
        for endpoint in endpoints {
            let lane = match old.iter().position(|lane| lane.endpoint == endpoint) {
                Some(i) => old.swap_remove(i),
                None => {
                    self.place = self.place.wrapping_add(GOLDEN);
                    let period = period(endpoint.method);
                    let first = self.start + period.mul_f64(f64::from(self.place) / f64::from(u32::MAX));
                    Lane {
                        endpoint,
                        next: following(first, now, period),
                        flight: None,
                    }
                }
            };
            self.lanes.push(lane);
        }
    }
    fn poll(&mut self, wire: &mut impl Wire, wait: Duration) -> Vec<(u64, Outcome)> {
        let mut outcomes = Vec::new();
        let end = wire.now() + wait;
        for lane in &mut self.lanes {
            let now = wire.now();
            if lane.flight.is_some() || lane.next > now {
                continue;
            }
            let Endpoint { key, address, method } = lane.endpoint;
            lane.next = following(lane.next, now, period(method));
            if let Some(account) = lane.tcp()
                && !self.budget.lock().unwrap().reserve(account, now)
            {
                continue;
            }
            self.seq = self.seq.wrapping_add(1);
            match wire.send(address, method, Shot { ttl: TTL, seq: self.seq }) {
                Ok(()) => lane.flight = Some((self.seq, now)),
                Err(fault) => {
                    lane.refund(self.budget, now);
                    outcomes.push((key, Outcome::Fault(fault)));
                }
            }
        }
        let wake = self
            .lanes
            .iter()
            .map(|lane| lane.flight.map_or(lane.next, |(_, sent)| sent + lane.patience()))
            .fold(end, Instant::min);
        let replies = wire.wait(wake.saturating_duration_since(wire.now()));
        if wire.now() > wake + LATE {
            for lane in &mut self.lanes {
                lane.flight = None;
            }
        }
        match replies {
            Ok(replies) => {
                for (seq, _, answer, at) in replies {
                    let found = self.lanes.iter_mut().find_map(|lane| {
                        let (_, sent) = lane.flight.take_if(|flight| flight.0 == seq)?;
                        Some((lane, sent))
                    });
                    let Some((lane, sent)) = found else { continue };
                    let arrived = matches!(answer, Answer::Arrived | Answer::Refused);
                    if !arrived {
                        lane.refund(self.budget, sent);
                    }
                    let delay = at - sent;
                    let received = arrived && delay < lane.patience();
                    outcomes.push((lane.endpoint.key, if received { Outcome::Received(delay) } else { Outcome::Lost }));
                }
                let now = wire.now();
                for lane in &mut self.lanes {
                    let patience = lane.patience();
                    if let Some((_, sent)) = lane.flight.take_if(|flight| now >= flight.1 + patience) {
                        lane.refund(self.budget, sent);
                        outcomes.push((lane.endpoint.key, Outcome::Lost));
                    }
                }
            }
            Err(fault) => {
                for lane in &mut self.lanes {
                    if let Some((_, sent)) = lane.flight.take() {
                        lane.refund(self.budget, sent);
                        outcomes.push((lane.endpoint.key, Outcome::Fault(fault)));
                    }
                }
            }
        }
        wire.retain(|seq| self.lanes.iter().any(|lane| lane.flight.is_some_and(|flight| flight.0 == seq)));
        outcomes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::net::{Ipv4Addr, TcpListener};

    const TCP: RouteMethod = RouteMethod::Tcp { port: 22 };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }
    fn endpoint(key: u64, last: u8, method: RouteMethod) -> Endpoint {
        Endpoint {
            key,
            address: [192, 0, 2, last].into(),
            method,
        }
    }
    fn icmp(count: u8) -> Vec<Endpoint> {
        (1..=count).map(|n| endpoint(n.into(), n, RouteMethod::Icmp)).collect()
    }

    struct Net {
        start: Instant,
        now: Instant,
        delays: HashMap<IpAddr, Duration>,
        flight: Vec<(Instant, u16, IpAddr)>,
        sent: Vec<(Duration, IpAddr)>,
        denied: Option<IpAddr>,
        broken: bool,
        pause: Duration,
    }
    impl Net {
        fn new() -> Self {
            let now = Instant::now();
            Self {
                start: now,
                now,
                delays: HashMap::new(),
                flight: Vec::new(),
                sent: Vec::new(),
                denied: None,
                broken: false,
                pause: Duration::ZERO,
            }
        }
        fn time(&self) -> Duration {
            self.now - self.start
        }
        fn times(&self, last: u8) -> Vec<Duration> {
            let to = IpAddr::from([192, 0, 2, last]);
            self.sent.iter().filter(|(_, ip)| *ip == to).map(|(at, _)| *at).collect()
        }
        fn run(&mut self, schedule: &mut Schedule, until: Duration) -> Vec<(u64, Outcome)> {
            let mut outcomes = Vec::new();
            while self.time() < until {
                let left = until - self.time();
                outcomes.extend(schedule.poll(self, left.min(ms(1000))));
            }
            outcomes
        }
    }
    impl Wire for Net {
        fn now(&self) -> Instant {
            self.now
        }
        fn send(&mut self, ip: IpAddr, _: RouteMethod, shot: Shot) -> Result<(), RouteFault> {
            if self.denied == Some(ip) {
                return Err(RouteFault::Denied);
            }
            self.sent.push((self.time(), ip));
            let delay = self.delays.get(&ip).copied().unwrap_or(ms(20));
            self.flight.push((self.now + delay, shot.seq, ip));
            Ok(())
        }
        fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
            if std::mem::take(&mut self.broken) {
                return Err(RouteFault::Network);
            }
            let next = self.flight.iter().map(|f| f.0).fold(self.now + wait, Instant::min).max(self.now) + std::mem::take(&mut self.pause);
            self.now = next;
            Ok(self.flight.extract_if(.., |f| f.0 <= next).map(|f| (f.1, f.2, Answer::Arrived, next)).collect())
        }
        fn retain(&mut self, _: impl Fn(u16) -> bool) {}
    }

    #[test]
    fn every_endpoint_has_its_own_place_in_the_interval() {
        let (budget, mut net) = (Mutex::default(), Net::new());
        let mut schedule = Schedule::new(&budget, net.now);
        let mut endpoints = icmp(31);
        endpoints.push(endpoint(32, 32, TCP));
        schedule.set(endpoints, net.now);
        let outcomes = net.run(&mut schedule, ms(600_000));
        let mut places = Vec::new();
        for n in 1..=32 {
            let interval = if n == 32 { ms(15_000) } else { ms(5000) };
            let times = net.times(n);
            assert!(times.windows(2).all(|pair| pair[1] - pair[0] == interval), "{n}: {times:?}");
            assert_eq!(times.len(), if n == 32 { 40 } else { 120 });
            let received = outcomes.iter().filter(|o| **o == (n.into(), Outcome::Received(ms(20)))).count();
            assert_eq!(received, times.len());
            places.push(times[0]);
        }
        places.truncate(31);
        places.sort();
        assert!(places.windows(2).all(|pair| pair[1] - pair[0] > ms(100)), "{places:?}");
    }

    #[test]
    fn a_ping_asks_all_at_once_and_waits_no_longer_than_told() {
        let mut net = Net::new();
        let addresses = [1, 2, 3, 4].map(|last| IpAddr::from([192, 0, 2, last]));
        net.delays = HashMap::from([(addresses[1], ms(300)), (addresses[2], ms(1500))]);
        net.denied = Some(addresses[3]);
        assert_eq!(once(&mut net, &addresses, ms(1000)), [Some(ms(20)), Some(ms(300)), None, None]);
        assert_eq!((net.time(), net.sent.len()), (ms(1000), 3));
        assert_eq!(once(&mut net, &addresses[..1], ms(1000)), [Some(ms(20))]);
        assert_eq!(net.time(), ms(1020), "it ends with the last answer");
        net.broken = true;
        assert_eq!(once(&mut net, &addresses[..1], ms(1000)), [None]);
        assert_eq!(once(&mut net, &[], ms(1000)), []);
    }

    #[test]
    fn late_answer_is_lost_once() {
        for (method, delay, timeout) in [(RouteMethod::Icmp, 2500, 2000), (TCP, 1500, 1000)] {
            let (budget, mut net) = (Mutex::default(), Net::new());
            let mut schedule = Schedule::new(&budget, net.now);
            let one = endpoint(1, 1, method);
            net.delays.insert(one.address, ms(delay));
            schedule.set(vec![one], net.now);
            while net.sent.is_empty() {
                assert_eq!(net.run(&mut schedule, net.time() + ms(1)), []);
            }
            let sent = net.times(1)[0];
            assert_eq!(net.run(&mut schedule, sent + ms(timeout - 1)), []);
            assert_eq!(net.run(&mut schedule, sent + ms(timeout)), [(1, Outcome::Lost)]);
            assert_eq!(net.run(&mut schedule, sent + ms(4000)), []);
        }
    }

    #[test]
    fn answer_never_reaches_another_endpoint() {
        let one = endpoint(1, 1, RouteMethod::Icmp);
        let two = endpoint(1, 2, RouteMethod::Icmp);
        for changed in [Endpoint { key: 3, ..one }, two] {
            let (budget, mut net) = (Mutex::default(), Net::new());
            let mut schedule = Schedule::new(&budget, net.now);
            net.delays.insert(one.address, ms(1900));
            schedule.set(vec![one], net.now);
            while net.sent.is_empty() {
                schedule.poll(&mut net, ms(1));
            }
            let sent = net.times(1)[0];
            schedule.set(vec![changed], net.now);
            let outcomes = net.run(&mut schedule, sent + ms(1950));
            assert!(
                outcomes.iter().all(|o| *o == (changed.key, Outcome::Received(ms(20)))),
                "{changed:?}: {outcomes:?}"
            );
        }
    }

    #[test]
    fn others_keep_their_schedule_when_one_comes_or_goes() {
        let times = |change: bool| {
            let (budget, mut net) = (Mutex::default(), Net::new());
            let mut schedule = Schedule::new(&budget, net.now);
            net.delays.extend(icmp(8).iter().map(|end| (end.address, ms(1500))));
            schedule.set(icmp(8), net.now);
            let mut outcomes = net.run(&mut schedule, ms(21_000));
            if change {
                let mut endpoints = icmp(9);
                endpoints.remove(3);
                schedule.set(endpoints, net.now);
            }
            outcomes.extend(net.run(&mut schedule, ms(60_000)));
            let count = |key: u64| outcomes.iter().filter(|o| o.0 == key).count();
            [1, 2, 3, 5, 6, 7, 8].map(|n| (net.times(n), count(n.into())))
        };
        assert_eq!(times(true), times(false));
    }

    #[test]
    fn pause_is_no_loss_and_is_not_made_up_for() {
        let (budget, mut net) = (Mutex::default(), Net::new());
        let mut schedule = Schedule::new(&budget, net.now);
        let mut endpoints = icmp(7);
        endpoints.push(endpoint(8, 8, TCP));
        for end in &endpoints {
            net.delays.insert(end.address, ms(900));
        }
        schedule.set(endpoints, net.now);
        net.run(&mut schedule, ms(20_000));
        while net.flight.len() < 2 {
            schedule.poll(&mut net, ms(1));
        }
        let places: Vec<_> = (1..=8).map(|n| net.times(n)[0]).collect();
        net.pause = ms(60_000);
        assert_eq!(schedule.poll(&mut net, ms(1000)), []);
        let resumed = net.time();
        net.sent.clear();
        let outcomes = net.run(&mut schedule, resumed + ms(31_000));
        assert!(outcomes.iter().all(|o| o.1 == Outcome::Received(ms(900))), "{outcomes:?}");
        for (n, place) in (1..=8).zip(places) {
            let times = net.times(n);
            let interval = if n == 8 { ms(15_000) } else { ms(5000) };
            let late = times.iter().filter(|at| (**at - place).as_nanos() % interval.as_nanos() != 0).count();
            assert!(late <= 2 && times.windows(2).all(|pair| pair[1] > pair[0]), "{n}: {times:?}");
            assert!(times.len() <= if n == 8 { 4 } else { 8 }, "{n}: {times:?}");
        }
    }

    #[test]
    fn short_delay_of_the_thread_counts_as_before() {
        for (pause, expected) in [(2000, vec![(1, Outcome::Lost)]), (2001, vec![])] {
            let (budget, mut net) = (Mutex::default(), Net::new());
            let mut schedule = Schedule::new(&budget, net.now);
            net.delays.insert([192, 0, 2, 1].into(), ms(9000));
            schedule.set(icmp(1), net.now);
            while net.sent.is_empty() {
                schedule.poll(&mut net, ms(1));
            }
            net.run(&mut schedule, net.times(1)[0] + ms(1000));
            net.pause = ms(pause);
            assert_eq!(schedule.poll(&mut net, ms(1000)), expected);
        }
    }

    #[test]
    fn probe_without_a_token_is_left_out() {
        let (budget, mut net) = (Mutex::default(), Net::new());
        let mut schedule = Schedule::new(&budget, net.now);
        let [one, two] = [endpoint(1, 1, TCP), endpoint(2, 1, TCP)];
        schedule.set(vec![one, two], net.now);
        while net.time() < ms(60_000) {
            while budget.lock().unwrap().reserve((one.address, 22), net.now) {}
            let until = net.time() + ms(100);
            assert_eq!(net.run(&mut schedule, until), []);
        }
        assert_eq!(net.sent, []);
        let outcomes = net.run(&mut schedule, ms(120_000));
        assert_eq!([1, 2].map(|key| outcomes.iter().filter(|o| o.0 == key).count()), [4, 4]);
    }

    #[test]
    fn connection_that_never_came_about_gives_its_token_back() {
        let (budget, mut net) = (Mutex::default(), Net::new());
        let one = endpoint(1, 1, TCP);
        for (delay, left) in [(ms(5000), 5), (ms(20), 4)] {
            net.delays.insert(one.address, delay);
            let mut schedule = Schedule::new(&budget, net.now);
            schedule.set(vec![one], net.now);
            while schedule.poll(&mut net, ms(1000)).is_empty() {}
            let taken = (0..6).filter(|_| budget.lock().unwrap().reserve((one.address, 22), net.now)).count();
            assert_eq!(taken, left);
            net.now += ms(20_000);
            net.flight.clear();
        }
    }

    #[test]
    fn fault_belongs_to_its_endpoint() {
        let (budget, mut net) = (Mutex::default(), Net::new());
        let mut schedule = Schedule::new(&budget, net.now);
        let endpoints = icmp(2);
        net.denied = Some(endpoints[0].address);
        schedule.set(endpoints, net.now);
        let mut outcomes = net.run(&mut schedule, ms(5000));
        outcomes.sort_by_key(|o| o.0);
        assert_eq!(outcomes, [(1, Outcome::Fault(RouteFault::Denied)), (2, Outcome::Received(ms(20)))]);

        net.denied = None;
        net.sent.clear();
        while net.sent.is_empty() {
            assert_eq!(schedule.poll(&mut net, ms(1)), []);
        }
        let first = 1 + u64::from(net.times(1).is_empty());
        net.broken = true;
        assert_eq!(schedule.poll(&mut net, ms(1)), [(first, Outcome::Fault(RouteFault::Network))]);
        net.flight.clear();
        let mut outcomes = net.run(&mut schedule, ms(15_000));
        outcomes.sort_by_key(|o| o.0);
        assert_eq!(outcomes.iter().filter(|o| o.0 == first).count(), 1);
        assert_eq!(outcomes.iter().filter(|o| o.0 == 3 - first).count(), 2);
        assert!(outcomes.iter().all(|o| o.1 == Outcome::Received(ms(20))), "{outcomes:?}");
    }

    #[test]
    fn loopback() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let open = listener.local_addr().unwrap().port();
        let spare = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let closed = spare.local_addr().unwrap().port();
        drop(spare);
        let mut methods = vec![RouteMethod::Tcp { port: open }, RouteMethod::Tcp { port: closed }];
        if cfg!(not(target_os = "linux")) {
            methods.push(RouteMethod::Icmp);
        }
        let mut pinger = Pinger::new();
        let endpoints: Vec<_> = methods
            .iter()
            .zip(0..)
            .map(|(&method, key)| Endpoint {
                key,
                address: Ipv4Addr::LOCALHOST.into(),
                method,
            })
            .collect();
        pinger.set(endpoints);
        for lane in &mut pinger.schedule.lanes {
            lane.next = Instant::now();
        }
        let end = Instant::now() + ms(3000);
        let mut outcomes = Vec::new();
        while outcomes.len() < methods.len() && Instant::now() < end {
            outcomes.extend(pinger.poll(ms(100)));
        }
        outcomes.sort_by_key(|o| o.0);
        assert_eq!(outcomes.len(), methods.len(), "{outcomes:?}");
        assert!(
            outcomes.iter().all(|o| matches!(o.1, Outcome::Received(delay) if delay < ms(1000))),
            "{outcomes:?}"
        );
    }
}
