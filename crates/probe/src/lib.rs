mod budget;
#[cfg(any(unix, test))]
mod packet;
mod pinger;
mod trace;
mod verdict;
use pinger::Wire;
pub use pinger::{Endpoint, Outcome, Pinger, ping};
use rokan_collect::route::*;
use std::{
    io,
    net::{IpAddr, ToSocketAddrs},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
};

type Watch<'a> = &'a mut dyn FnMut(Option<&RouteReport>) -> bool;

fn lookup(name: &str) -> io::Result<Vec<IpAddr>> {
    Ok((name, 0).to_socket_addrs()?.map(|addr| addr.ip()).collect())
}

fn resolve(request: &RouteRequest, lookup: fn(&str) -> io::Result<Vec<IpAddr>>, watch: Watch) -> Result<Option<IpAddr>, RouteFault> {
    let addresses = match request.target.parse() {
        Ok(ip) => vec![ip],
        Err(_) => {
            let name = request.target.clone();
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || tx.send(lookup(&name)));
            loop {
                if !watch(None) {
                    return Ok(None);
                }
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Err(RecvTimeoutError::Timeout) => {}
                    found => break found.map_err(|_| RouteFault::Resolve)?.map_err(|_| RouteFault::Resolve)?,
                }
            }
        }
    };
    usable(addresses, request.family).map(Some)
}

/// Blocks while the name is looked up.
pub fn address(target: &str) -> Result<IpAddr, RouteFault> {
    let addresses = match target.parse() {
        Ok(ip) => vec![ip],
        Err(_) => lookup(target).map_err(|_| RouteFault::Resolve)?,
    };
    usable(addresses, None)
}

fn usable(addresses: Vec<IpAddr>, family: Option<IpFamily>) -> Result<IpAddr, RouteFault> {
    let ip = addresses
        .into_iter()
        .map(|ip| ip.to_canonical())
        .find(|ip| family.is_none_or(|f| ip.is_ipv4() == (f == IpFamily::V4)))
        .ok_or(RouteFault::Resolve)?;
    if ip.is_unspecified() || ip.is_multicast() || matches!(ip,IpAddr::V4(v4) if v4.is_broadcast()) {
        return Err(RouteFault::Address);
    }
    Ok(ip)
}

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::Sockets;
#[cfg(windows)]
mod windows;
use std::time::{Duration, Instant};
use trace::{Answer, Shot, Trace};
#[cfg(windows)]
use windows::Sockets;

type Reply = (u16, IpAddr, Answer, Instant);

trait Link {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn send(&mut self, shot: Shot) -> Result<bool, RouteFault>;
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault>;
    fn retain(&mut self, trace: &Trace);
}

struct Transport {
    ip: IpAddr,
    method: RouteMethod,
    sockets: Sockets,
}

impl Transport {
    fn new(ip: IpAddr, method: RouteMethod) -> Result<Self, RouteFault> {
        let mut sockets = Sockets::new();
        sockets.open(ip, method)?;
        Ok(Self { ip, method, sockets })
    }
}

impl Link for Transport {
    fn send(&mut self, shot: Shot) -> Result<bool, RouteFault> {
        self.sockets.shoot(self.ip, self.method, shot)
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        self.sockets.wait(wait)
    }
    fn retain(&mut self, trace: &Trace) {
        self.sockets.retain(|seq| trace.pending(seq));
    }
}

/// Blocks until the run ends. Return false from the callback to stop.
pub fn run(request: &RouteRequest, watch: Watch) -> Result<(), RouteFault> {
    let Some(target) = resolve(request, lookup, watch)? else { return Ok(()) };
    let tcp = match request.method {
        RouteMethod::Icmp => None,
        RouteMethod::Tcp { port } => Some(((target, port), budget::shared())),
    };
    let mut link = Transport::new(target, request.method)?;
    measure(Trace::new(target, tcp, link.now()), &mut link, watch)
}

fn measure(mut trace: Trace, link: &mut impl Link, watch: Watch) -> Result<(), RouteFault> {
    let mut previous = None;
    let mut report_at = link.now();
    loop {
        if !watch(None) {
            return Ok(());
        }
        let now = link.now();
        if now >= trace.stop {
            return Ok(());
        }
        if let Some(shot) = trace.due(now)
            && !link.send(shot)?
        {
            trace.skip(shot.seq);
        }
        let wait = trace.wake().min(now + Duration::from_millis(100)).saturating_duration_since(link.now());
        for (seq, from, what, at) in link.wait(wait)? {
            trace.answer(seq, from, what, at);
        }
        let now = link.now();
        trace.expire(now);
        link.retain(&trace);
        if now >= report_at {
            let report = trace.report();
            if Some(&report) != previous.as_ref() {
                if !watch(Some(&report)) {
                    return Ok(());
                }
                previous = Some(report);
                report_at = link.now() + Duration::from_millis(250);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{budget::Budget, *};
    use std::{cell::Cell, sync::Mutex};

    struct Net<'a> {
        clock: &'a Cell<Instant>,
        up: Instant,
        hop: u8,
        delay: Duration,
        flight: Vec<(Instant, u16)>,
        reached: Vec<Instant>,
    }
    impl Link for Net<'_> {
        fn now(&self) -> Instant {
            self.clock.get()
        }
        fn send(&mut self, shot: Shot) -> Result<bool, RouteFault> {
            let now = self.now();
            if shot.ttl >= self.hop && now >= self.up {
                self.reached.push(now);
                self.flight.push((now + self.delay, shot.seq));
            }
            Ok(true)
        }
        fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
            let now = self.now();
            let next = self.flight.iter().map(|f| f.0).fold(now + wait, Instant::min).max(now);
            self.clock.set(next);
            Ok(self
                .flight
                .extract_if(.., |f| f.0 <= next)
                .map(|f| (f.1, TARGET, Answer::Arrived, next))
                .collect())
        }
        fn retain(&mut self, trace: &Trace) {
            self.flight.retain(|f| trace.pending(f.1));
        }
    }
    const TARGET: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));

    fn simulate(hop: u8, delay: u64, up: u64, busy: u64, runs: u64) -> (RouteReport, Vec<Instant>) {
        let start = Instant::now();
        let clock = Cell::new(start);
        let ms = Duration::from_millis;
        let budget = Mutex::new(Budget::default());
        let mut net = Net {
            clock: &clock,
            up: start + ms(up),
            hop,
            delay: ms(delay),
            flight: vec![],
            reached: vec![],
        };
        let mut last = None;
        for _ in 0..runs {
            let end = clock.get() + ms(60000 / runs);
            let trace = Trace::new(TARGET, Some(((TARGET, 22), &budget)), clock.get());
            measure(trace, &mut net, &mut |report| {
                if let Some(report) = report {
                    last = Some(report.clone());
                    clock.set(clock.get() + ms(busy));
                }
                clock.get() < end
            })
            .unwrap();
            net.flight.clear();
        }
        (last.unwrap(), net.reached)
    }

    #[test]
    fn slow_name_does_not_hold_up_the_end_of_a_run() {
        let request = RouteRequest {
            target: "slow.test".into(),
            method: RouteMethod::Icmp,
            family: None,
        };
        let mut left = 3;
        let found = resolve(
            &request,
            |_| loop {
                thread::park()
            },
            &mut |_| {
                left -= 1;
                left > 0
            },
        );
        assert_eq!((found, left), (Ok(None), 0));
    }
    #[test]
    fn target_is_never_reached_more_often_than_allowed() {
        for (hop, delay, up, busy, runs) in [
            (6, 450, 0, 0, 1),
            (26, 50, 0, 0, 1),
            (1, 300, 0, 1500, 1),
            (3, 450, 15000, 0, 1),
            (6, 450, 0, 0, 20),
        ] {
            let (_, reached) = simulate(hop, delay, up, busy, runs);
            for (i, first) in reached.iter().enumerate() {
                for (n, at) in reached[i..].iter().enumerate() {
                    let time = *at - *first;
                    assert!(
                        (n as u64) < 5 + time.as_secs() / 2,
                        "hop {hop}, delay {delay}, up {up}, busy {busy}, runs {runs}: {} in {time:?}",
                        n + 1
                    );
                }
            }
        }
    }
    #[test]
    fn first_sweep_leaves_no_hop_out() {
        for hop in [26, 27] {
            let (report, _) = simulate(hop, 50, 0, 0, 1);
            assert_eq!((report.end, report.hops.len()), (RouteEnd::Reached, hop.into()));
        }
    }
}
