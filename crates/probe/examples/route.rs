use rokan_collect::route::{IpFamily, RouteMethod, RouteRequest};
use std::{
    io,
    net::TcpListener,
    time::{Duration, Instant},
};

fn main() {
    let mut args = std::env::args().skip(1);
    let target = args.next().unwrap();
    if target == "listen" {
        let port = args.next().unwrap().parse::<u16>().unwrap();
        let seconds = args.next().unwrap().parse().unwrap();
        let listener = TcpListener::bind(("::", port)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut count = 0;
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            match listener.accept() {
                Ok(_) => count += 1,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("{e}"),
            }
        }
        println!("{count}");
        return;
    }
    let mut request = RouteRequest {
        target,
        method: RouteMethod::Icmp,
        family: None,
    };
    let mut seconds = 10;
    let mut runs = 1;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--tcp" => {
                request.method = RouteMethod::Tcp {
                    port: args.next().unwrap().parse().unwrap(),
                }
            }
            "--v4" => request.family = Some(IpFamily::V4),
            "--v6" => request.family = Some(IpFamily::V6),
            "--runs" => runs = args.next().unwrap().parse().unwrap(),
            "--seconds" => seconds = args.next().unwrap().parse().unwrap(),
            _ => panic!("unknown option {flag}"),
        }
    }
    let mut last = None;
    for _ in 0..runs {
        let end = Instant::now() + Duration::from_secs(seconds);
        rokan_probe::run(&request, &mut |report| {
            if let Some(report) = report {
                last = Some(report.clone());
            }
            Instant::now() < end
        })
        .unwrap();
    }
    println!("{}", serde_json::to_string(&last).unwrap());
}
