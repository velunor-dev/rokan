//! ping <seconds> <copies> <address or address:port>...
//! Prints one line of JSON: per target the outcomes in order (R, L or F) and the average and largest delay.
fn main() {
    #[cfg(unix)]
    unix::main();
}

#[cfg(unix)]
mod unix {
    use rokan_collect::route::RouteMethod;
    use rokan_probe::{Endpoint, Outcome, Pinger};
    use std::{
        net::SocketAddr,
        time::{Duration, Instant},
    };

    pub fn main() {
        let mut args = std::env::args().skip(1);
        let seconds = args.next().unwrap().parse().unwrap();
        let copies: u64 = args.next().unwrap().parse().unwrap();
        let targets: Vec<_> = args
            .map(|text| match text.parse::<SocketAddr>() {
                Ok(end) => (end.ip(), RouteMethod::Tcp { port: end.port() }),
                Err(_) => (text.parse().unwrap(), RouteMethod::Icmp),
            })
            .collect();
        let count = targets.len();
        let mut pinger = Pinger::new();
        pinger.set(
            (0..copies * count as u64)
                .map(|key| {
                    let (address, method) = targets[key as usize % count];
                    Endpoint { key, address, method }
                })
                .collect(),
        );
        let mut results = vec![(String::new(), Vec::new()); count];
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            for (key, outcome) in pinger.poll(end.saturating_duration_since(Instant::now())) {
                let (order, delays) = &mut results[key as usize % count];
                order.push(match outcome {
                    Outcome::Received(delay) => {
                        delays.push(delay.as_micros() as u64);
                        'R'
                    }
                    Outcome::Lost => 'L',
                    Outcome::Fault(_) => 'F',
                });
            }
        }
        let report: Vec<_> = results
            .iter()
            .map(|(order, delays)| {
                serde_json::json!({
                    "order": order,
                    "average": delays.iter().sum::<u64>().checked_div(delays.len() as u64),
                    "max": delays.iter().max(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string(&report).unwrap());
    }
}
