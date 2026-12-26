//! Measure throughput over a shared window and latency over TCP connection attempts. Use
//! nonblocking connects to observe cancellation.
//! Apple hosts may leave SIGPIPE at its default, so suppress it on each raw socket.
//! Only tests inject endpoints and plaintext. Neither is taken from the wire.
//! shortcut: system name resolution cannot be interrupted. On cancellation or timeout
//! at most 16 lookups per process can linger without connecting. Each round shares
//! one lookup per host. A cancellable system resolver is needed to reclaim that thread immediately.
//! On Windows a one-time loopback bind lets std::net initialize Winsock before the
//! first raw WSASocketW call, even if address resolution needed no system lookup.

#[cfg(all(feature = "net", any(unix, windows)))]
mod http;

#[cfg(all(feature = "net", any(unix, windows)))]
pub(super) use enabled::measure;

use crate::{NetFault, Network, Runner, Scale};

#[derive(Clone, Copy, Debug)]
pub enum Tls {
    Webpki,
    Plain,
}

#[derive(Clone, Debug)]
pub struct Endpoints {
    pub speed: (String, u16),
    pub regions: Vec<(String, String, u16)>,
}

const SPEED: &str = "speed.cloudflare.com";
pub(crate) const REGIONS: [(&str, &str); 10] = [
    ("cf", SPEED),
    ("us-west", "ec2.us-west-1.amazonaws.com"),
    ("us-east", "ec2.us-east-1.amazonaws.com"),
    ("eu", "ec2.eu-central-1.amazonaws.com"),
    ("tokyo", "ec2.ap-northeast-1.amazonaws.com"),
    ("singapore", "ec2.ap-southeast-1.amazonaws.com"),
    ("hongkong", "ec2.ap-east-1.amazonaws.com"),
    ("hangzhou", "oss-cn-hangzhou.aliyuncs.com"),
    ("beijing", "oss-cn-beijing.aliyuncs.com"),
    ("shenzhen", "oss-cn-shenzhen.aliyuncs.com"),
];

impl Endpoints {
    pub fn fixed() -> Self {
        Self {
            speed: (SPEED.into(), 443),
            regions: REGIONS.into_iter().map(|(key, host)| (key.into(), host.into(), 443)).collect(),
        }
    }
}

#[cfg(not(all(feature = "net", any(unix, windows))))]
pub(super) fn measure(_: &mut Runner, _: &Scale, _: Endpoints, _: Tls) -> Network {
    Network::Failed(NetFault::Unsupported)
}

#[cfg(all(feature = "net", any(unix, windows)))]
mod enabled {
    use super::*;
    use crate::{Latency, Stage};
    use std::io;
    use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
    #[cfg(unix)]
    use std::os::fd::FromRawFd;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    const PROBES: usize = 3;
    const TIMEOUT: Duration = Duration::from_secs(2);
    const POLL: Duration = Duration::from_millis(50);

    #[derive(Clone, Copy)]
    pub(super) struct Window<'a> {
        pub start: Instant,
        pub end: Instant,
        cancel: &'a AtomicBool,
    }

    static RESOLVING: AtomicUsize = AtomicUsize::new(0);

    struct ResolverSlot;

    impl Drop for ResolverSlot {
        fn drop(&mut self) {
            RESOLVING.fetch_sub(1, Ordering::Relaxed);
        }
    }

    type Lookup = fn(&str, u16) -> io::Result<Vec<SocketAddr>>;

    impl Window<'_> {
        pub fn active(&self) -> bool {
            !self.cancel.load(Ordering::Relaxed) && Instant::now() < self.end
        }

        fn resolve(&self, lookup: Lookup, host: &str, port: u16) -> Result<Vec<SocketAddr>, NetFault> {
            if let Ok(ip) = host.parse() {
                return Ok(vec![SocketAddr::new(ip, port)]);
            }
            RESOLVING
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 16).then_some(n + 1))
                .map_err(|_| NetFault::Dns)?;
            let slot = ResolverSlot;
            let host = host.to_owned();
            let (send, recv) = mpsc::channel();
            thread::Builder::new()
                .spawn(move || {
                    let result = lookup(&host, port);
                    drop(slot);
                    let _ = send.send(result);
                })
                .map_err(|_| NetFault::Dns)?;
            let deadline = self.end.min(Instant::now() + TIMEOUT);
            while self.active() && Instant::now() < deadline {
                match recv.recv_timeout(POLL.min(deadline.saturating_duration_since(Instant::now()))) {
                    Ok(Ok(addrs)) if !addrs.is_empty() => return Ok(addrs),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    _ => return Err(NetFault::Dns),
                }
            }
            Err(NetFault::Timeout)
        }

        fn connect(&self, addresses: &[SocketAddr], port: u16) -> Result<(TcpStream, Duration), NetFault> {
            self.connect_with(addresses, |addr, deadline| {
                let mut addr = *addr;
                addr.set_port(port);
                self.connect_one(&addr, deadline)
            })
        }

        fn connect_with(
            &self,
            addresses: &[SocketAddr],
            mut attempt: impl FnMut(&SocketAddr, Instant) -> Result<TcpStream, NetFault>,
        ) -> Result<(TcpStream, Duration), NetFault> {
            let deadline = self.end.min(Instant::now() + TIMEOUT);
            let mut candidates = addresses.to_vec();
            if let Some(i) = candidates.iter().position(|a| a.is_ipv4() != candidates[0].is_ipv4()) {
                candidates[1..=i].rotate_right(1);
            }
            let mut fault = NetFault::Connect;
            for (i, addr) in candidates.iter().enumerate() {
                let start = Instant::now();
                if !self.active() || start >= deadline {
                    return Err(NetFault::Timeout);
                }
                let budget = (deadline - start) / (candidates.len() - i) as u32;
                match attempt(addr, start + budget) {
                    Ok(socket) => return Ok((socket, start.elapsed())),
                    Err(e) => fault = e,
                }
            }
            Err(fault)
        }

        #[cfg(windows)]
        fn connect_one(&self, addr: &SocketAddr, deadline: Instant) -> Result<TcpStream, NetFault> {
            use std::os::windows::io::FromRawSocket;
            use windows_sys::Win32::Networking::WinSock::*;

            static INIT: std::sync::Once = std::sync::Once::new();
            INIT.call_once(|| {
                let _ = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0));
            });
            let domain = if addr.is_ipv4() { AF_INET } else { AF_INET6 };
            let flags = WSA_FLAG_NO_HANDLE_INHERIT | WSA_FLAG_OVERLAPPED;
            let fd = unsafe { WSASocketW(domain.into(), SOCK_STREAM, IPPROTO_TCP, std::ptr::null(), 0, flags) };
            if fd == INVALID_SOCKET {
                return Err(NetFault::Connect);
            }
            let socket = unsafe { TcpStream::from_raw_socket(fd as _) };
            if unsafe { ioctlsocket(fd, FIONBIO, &mut 1) } != 0 {
                return Err(NetFault::Connect);
            }
            let result = match addr {
                SocketAddr::V4(a) => {
                    let address = SOCKADDR_IN {
                        sin_family: domain,
                        sin_port: a.port().to_be(),
                        sin_addr: IN_ADDR {
                            S_un: IN_ADDR_0 {
                                S_addr: u32::from_ne_bytes(a.ip().octets()),
                            },
                        },
                        sin_zero: [0; 8],
                    };
                    unsafe { connect(fd, (&raw const address).cast(), size_of_val(&address) as _) }
                }
                SocketAddr::V6(a) => {
                    let address = SOCKADDR_IN6 {
                        sin6_family: domain,
                        sin6_port: a.port().to_be(),
                        sin6_flowinfo: a.flowinfo().to_be(),
                        sin6_addr: IN6_ADDR {
                            u: IN6_ADDR_0 { Byte: a.ip().octets() },
                        },
                        Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: a.scope_id() },
                    };
                    unsafe { connect(fd, (&raw const address).cast(), size_of_val(&address) as _) }
                }
            };
            if result == SOCKET_ERROR {
                if unsafe { WSAGetLastError() } != WSAEWOULDBLOCK {
                    return Err(NetFault::Connect);
                }
                let mut poll = WSAPOLLFD {
                    fd,
                    events: POLLWRNORM,
                    revents: 0,
                };
                while self.active() && Instant::now() < deadline {
                    let wait = POLL.min(deadline.saturating_duration_since(Instant::now()));
                    if unsafe { WSAPoll(&mut poll, 1, wait.as_millis().max(1) as i32) } != 0 {
                        break;
                    }
                }
                if !self.active() || Instant::now() >= deadline {
                    return Err(NetFault::Timeout);
                }
                if poll.revents & POLLWRNORM == 0 || !matches!(socket.take_error(), Ok(None)) {
                    return Err(NetFault::Connect);
                }
            }
            socket.set_nonblocking(false).map_err(|_| NetFault::Connect)?;
            Ok(socket)
        }

        #[cfg(unix)]
        fn connect_one(&self, addr: &SocketAddr, deadline: Instant) -> Result<TcpStream, NetFault> {
            let domain = if addr.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 };
            let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM, 0) };
            if fd < 0 {
                return Err(NetFault::Connect);
            }
            let socket = unsafe { TcpStream::from_raw_fd(fd) };
            #[cfg(target_vendor = "apple")]
            {
                let one: libc::c_int = 1;
                if unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_NOSIGPIPE, (&raw const one).cast(), size_of_val(&one) as _) } < 0 {
                    return Err(NetFault::Connect);
                }
            }
            if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
                return Err(NetFault::Connect);
            }
            socket.set_nonblocking(true).map_err(|_| NetFault::Connect)?;
            let result = match addr {
                SocketAddr::V4(a) => {
                    let mut address: libc::sockaddr_in = unsafe { std::mem::zeroed() };
                    address.sin_family = domain as _;
                    address.sin_port = a.port().to_be();
                    address.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
                    unsafe { libc::connect(fd, (&raw const address).cast(), size_of_val(&address) as _) }
                }
                SocketAddr::V6(a) => {
                    let mut address: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
                    address.sin6_family = domain as _;
                    address.sin6_port = a.port().to_be();
                    address.sin6_addr.s6_addr = a.ip().octets();
                    address.sin6_scope_id = a.scope_id();
                    unsafe { libc::connect(fd, (&raw const address).cast(), size_of_val(&address) as _) }
                }
            };
            if result < 0 {
                if io::Error::last_os_error().raw_os_error() != Some(libc::EINPROGRESS) {
                    return Err(NetFault::Connect);
                }
                let mut poll = libc::pollfd {
                    fd,
                    events: libc::POLLOUT,
                    revents: 0,
                };
                while self.active() && Instant::now() < deadline {
                    let wait = POLL.min(deadline.saturating_duration_since(Instant::now()));
                    if unsafe { libc::poll(&mut poll, 1, wait.as_millis().max(1) as _) } != 0 {
                        break;
                    }
                }
                if !self.active() || Instant::now() >= deadline {
                    return Err(NetFault::Timeout);
                }
                if poll.revents & libc::POLLOUT == 0 || !matches!(socket.take_error(), Ok(None)) {
                    return Err(NetFault::Connect);
                }
            }
            socket.set_nonblocking(false).map_err(|_| NetFault::Connect)?;
            Ok(socket)
        }
    }

    fn parallel<T: Send>(
        runner: &mut Runner,
        stage: Stage,
        duration: Duration,
        count: usize,
        work: impl Fn(Window, usize) -> Result<T, NetFault> + Sync,
    ) -> Vec<Result<T, NetFault>> {
        if runner.cancelled() {
            return Vec::new();
        }
        runner.report(stage, 0.0);
        let start = Instant::now();
        let window = Window {
            start,
            end: start + duration,
            cancel: runner.cancel,
        };
        let results = thread::scope(|scope| {
            let mut workers = Vec::new();
            let work = &work;
            for i in 0..count {
                if !window.active() {
                    break;
                }
                workers.push(thread::Builder::new().spawn_scoped(scope, move || work(window, i)));
            }
            while window.active() && workers.iter().flatten().any(|w| !w.is_finished()) {
                let fraction = start.elapsed().div_duration_f32(duration);
                if fraction < 1.0 {
                    runner.report(stage, fraction);
                }
                thread::sleep(Duration::from_millis(10));
            }
            workers
                .into_iter()
                .map(|w| w.ok().and_then(|w| w.join().ok()).unwrap_or(Err(NetFault::Connect)))
                .collect()
        });
        if !runner.cancelled() {
            runner.report(stage, 1.0);
        }
        results
    }

    pub(super) fn median(samples: [Option<f64>; PROBES]) -> Option<f64> {
        let mut times: Vec<_> = samples.into_iter().flatten().collect();
        times.sort_unstable_by(f64::total_cmp);
        let mid = times.len() / 2;
        let high = *times.get(mid)?;
        let low = times[(times.len() - 1) / 2];
        Some(((low + high) * 5.0).round() / 10.0)
    }

    pub(crate) fn measure(runner: &mut Runner, scale: &Scale, endpoints: Endpoints, tls: Tls) -> Network {
        measure_with(runner, scale, endpoints, tls, |host, port| {
            (host, port).to_socket_addrs().map(Iterator::collect)
        })
    }

    fn measure_with(runner: &mut Runner, scale: &Scale, endpoints: Endpoints, tls: Tls, lookup: Lookup) -> Network {
        let config = match tls {
            Tls::Webpki => http::webpki_config().map(Arc::new).map(Some),
            Tls::Plain => Ok(None),
        };
        let (host, port) = endpoints.speed;
        let regions = endpoints.regions;
        let addresses: std::collections::HashMap<_, _> = std::iter::once(&host)
            .chain(regions.iter().map(|(_, name, _)| name))
            .map(|name| (name, OnceLock::new()))
            .collect();
        let resolve = |window: Window, name: &String, port| addresses[name].get_or_init(|| window.resolve(lookup, name, port)).as_ref().map_err(|e| *e);
        let warmup = Duration::from_millis(500).min(scale.net / 10);
        let mut speed = |stage| {
            let results = parallel(runner, stage, scale.net, scale.net_streams, |window, _| {
                let config = config.clone()?;
                let addrs = resolve(window, &host, port)?;
                let mut bytes = 0;
                while window.active() {
                    let result = window
                        .connect(addrs, port)
                        .and_then(|(socket, _)| http::transfer(socket, &host, config.clone(), stage, window, warmup));
                    match result {
                        Ok((n, reconnect)) => {
                            bytes += n;
                            if !reconnect {
                                break;
                            }
                        }
                        Err(_) if bytes > 0 => break,
                        Err(fault) => return Err(fault),
                    }
                }
                Ok(bytes)
            });
            if let Some(Err(fault)) = results.first()
                && results.iter().all(Result::is_err)
            {
                return Err(*fault);
            }
            let bytes = results.iter().flatten().sum::<u64>();
            if bytes == 0 {
                Err(NetFault::Timeout)
            } else {
                Ok(bytes as f64 * 8.0 / (scale.net - warmup).as_secs_f64() / 1e6)
            }
        };
        let down = speed(Stage::NetDown);
        let up = speed(Stage::NetUp);
        let samples = parallel(runner, Stage::Latency, Duration::from_secs(3), regions.len() * PROBES, |window, i| {
            let (_, host, port) = &regions[i / PROBES];
            let addrs = resolve(window, host, *port)?;
            let (_, elapsed) = window.connect(addrs, *port)?;
            Ok(elapsed.as_secs_f64() * 1000.0)
        });
        let mut samples = samples.into_iter();
        let latency = regions
            .into_iter()
            .map(|(region, _, _)| Latency {
                region,
                ms: median(std::array::from_fn(|_| samples.next()?.ok())),
            })
            .collect();
        Network::Measured {
            down_mbps: down.ok(),
            up_mbps: up.ok(),
            down_fault: down.err(),
            up_fault: up.err(),
            latency,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn isolated() -> bool {
            if std::env::var_os("ROKAN_NET_TEST_CHILD").is_some() {
                return true;
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", thread::current().name().unwrap()])
                .env("ROKAN_NET_TEST_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success(), "{status}");
            false
        }

        #[test]
        fn cancelled_lookups_hold_at_most_sixteen_slots() {
            if !isolated() {
                return;
            }
            static STARTED: AtomicUsize = AtomicUsize::new(0);
            static RELEASE: AtomicBool = AtomicBool::new(false);
            fn blocked(_: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
                STARTED.fetch_add(1, Ordering::Relaxed);
                while !RELEASE.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(vec![([127, 0, 0, 1], port).into()])
            }

            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = server.local_addr().unwrap().port();
            for n in 1..=16 {
                let cancel = AtomicBool::new(false);
                let start = Instant::now();
                let mut progress = |_| {
                    if STARTED.load(Ordering::Relaxed) == n {
                        cancel.store(true, Ordering::Relaxed);
                    }
                };
                let mut runner = Runner {
                    cancel: &cancel,
                    progress: &mut progress,
                    last: start,
                };
                measure_with(
                    &mut runner,
                    &Scale::FULL,
                    Endpoints {
                        speed: ("blocked.test".into(), port),
                        regions: vec![],
                    },
                    Tls::Plain,
                    blocked,
                );
                assert!(cancel.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(1));
            }
            let start = Instant::now();
            let window = Window {
                start,
                end: start + Duration::from_millis(500),
                cancel: &AtomicBool::new(false),
            };
            let result = window.resolve(blocked, "blocked.test", port);
            RELEASE.store(true, Ordering::Relaxed);
            assert_eq!(result, Err(NetFault::Dns));
            assert!(start.elapsed() < Duration::from_millis(200));
            assert_eq!(STARTED.load(Ordering::Relaxed), 16);
            while RESOLVING.load(Ordering::Relaxed) != 0 && window.active() {
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(RESOLVING.load(Ordering::Relaxed), 0);
            assert!(window.resolve(blocked, "blocked.test", port).is_ok());
            server.set_nonblocking(true).unwrap();
            assert_eq!(server.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        }

        #[test]
        fn one_lookup_per_host_across_speed_and_latency() {
            static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
            let mut runner = Runner {
                cancel: &AtomicBool::new(false),
                progress: &mut |_| {},
                last: Instant::now(),
            };
            let endpoints = Endpoints {
                speed: ("shared.test".into(), 443),
                regions: vec![("cf".into(), "shared.test".into(), 443)],
            };
            measure_with(&mut runner, &Scale::FULL, endpoints, Tls::Plain, |_, _| {
                LOOKUPS.fetch_add(1, Ordering::Relaxed);
                Ok(vec![])
            });
            assert_eq!(LOOKUPS.load(Ordering::Relaxed), 1);
        }

        #[test]
        fn silent_address_leaves_time_for_the_other_family() {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let reachable = server.local_addr().unwrap();
            let silent = "[::1]:443".parse().unwrap();
            let start = Instant::now();
            let window = Window {
                start,
                end: start + Duration::from_millis(450),
                cancel: &AtomicBool::new(false),
            };
            let mut tried = vec![];
            let result = window.connect_with(&[silent, silent, reachable], |addr, deadline| {
                tried.push(*addr);
                if *addr == reachable {
                    window.connect_one(addr, deadline)
                } else {
                    thread::sleep(deadline.saturating_duration_since(Instant::now()));
                    Err(NetFault::Timeout)
                }
            });
            assert_eq!(tried, [silent, reachable]);
            let (_, elapsed) = result.unwrap();
            assert!(elapsed < Duration::from_millis(100));
        }

        #[test]
        fn silent_addresses_share_one_timeout() {
            let start = Instant::now();
            let window = Window {
                start,
                end: start + Duration::from_millis(300),
                cancel: &AtomicBool::new(false),
            };
            let mut tried = 0;
            let result = window.connect_with(&[([127, 0, 0, 1], 443).into(); 3], |_, deadline| {
                tried += 1;
                thread::sleep(deadline.saturating_duration_since(Instant::now()));
                Err(NetFault::Timeout)
            });
            assert_eq!(result.unwrap_err(), NetFault::Timeout);
            assert_eq!(tried, 3);
            assert!(start.elapsed() < Duration::from_millis(500));
        }

        #[cfg(target_vendor = "apple")]
        #[test]
        fn broken_pipe_is_an_error_with_default_sigpipe() {
            use std::io::{Read, Write};
            if !isolated() {
                return;
            }
            unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let start = Instant::now();
            let window = Window {
                start,
                end: start + TIMEOUT,
                cancel: &AtomicBool::new(false),
            };
            let addr = server.local_addr().unwrap();
            let (mut socket, _) = window.connect(&[addr], addr.port()).unwrap();
            drop(server.accept().unwrap());
            assert_eq!(socket.read(&mut [0]).unwrap(), 0);
            socket.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(socket.write(b"x").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn wire_round_trips_network_and_old_decoder_skips_it() {
        let spec = Spec::from_names(&["cpu", "net"], Default::default()).unwrap();
        assert_eq!(spec.items, [Item::Cpu, Item::Net]);
        let old = "version 1\ncpu null null 0\nmemory 45\ndisk -\n";
        let text = format!("{old}net 12.5 http cf 1.2 tokyo -\n");
        let outcome = decode_outcome(&text).unwrap();
        assert_eq!(
            outcome.network,
            Network::Measured {
                down_mbps: Some(12.5),
                up_mbps: None,
                down_fault: None,
                up_fault: Some(NetFault::Http),
                latency: vec![
                    Latency {
                        region: "cf".into(),
                        ms: Some(1.2)
                    },
                    Latency {
                        region: "tokyo".into(),
                        ms: None
                    }
                ],
            }
        );
        assert_eq!(encode_outcome(&outcome), text);
        let hardware = decode_outcome(old).unwrap();
        assert_eq!(hardware.network, Network::NotRun);
        assert_eq!(wire::decode_hardware(&text), Some(hardware));
        for stage in [Stage::NetDown, Stage::NetUp, Stage::Latency] {
            let p = Progress { stage, fraction: 0.25 };
            assert_eq!(decode_progress(&encode_progress(&p)), Some(p));
        }
        for bad in [
            "net",
            "net 1",
            "net 1 NaN",
            "net 1 2 cf",
            "net dns bad",
            "net 1 2 cf - cf 1",
            "net 1 2 cf -1",
            "net 1 2\nnet 3 4",
        ] {
            assert_eq!(decode_outcome(&format!("{old}{bad}")), None, "{bad}");
        }
        assert_eq!(encode_outcome(&decode_outcome(old).unwrap()), old);
        for row in ["net dns tls", "net connect timeout cf -", "net failed unsupported"] {
            let text = format!("{old}{row}\n");
            assert_eq!(encode_outcome(&decode_outcome(&text).unwrap()), text);
        }
    }

    #[test]
    fn decoding_history_drops_unbounded_unknown_regions() {
        let old = "version 1\ncpu null null 0\nmemory 45\ndisk -\n";
        let mut text = format!("{old}net 1 2 {} 1", "x".repeat(65536));
        for i in 1..=500 {
            text.push_str(&format!(" {} -", "z".repeat(i)));
        }
        for (region, _, _) in Endpoints::fixed().regions {
            text.push_str(&format!(" {region} 2"));
        }
        let record = decode_outcome(&text).unwrap();
        let Network::Measured { latency, .. } = &record.network else { panic!() };
        assert_eq!(latency.len(), 10);
        assert_eq!(decode_outcome(&encode_outcome(&record)), Some(record));
        assert!(decode_outcome(&format!("{text} cf 3")).is_none());
    }

    #[cfg(not(all(feature = "net", any(unix, windows))))]
    #[test]
    fn unsupported_network_keeps_hardware() {
        let spec = Spec::from_names(&["cpu", "net"], Default::default()).unwrap();
        let result = run(&spec, &crate::tests::SMALL, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert!(result.cpu_single.is_some());
        assert_eq!(result.network, Network::Failed(NetFault::Unsupported));
        assert_eq!(decode_outcome(&encode_outcome(&result)), Some(result));
    }
}

#[cfg(all(test, feature = "net", any(unix, windows)))]
mod network_tests {
    use crate::tests::SMALL;
    use crate::*;
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn listener() -> TcpListener {
        let socket = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        socket.set_nonblocking(true).unwrap();
        socket
    }

    fn local(socket: &TcpListener) -> Endpoints {
        Endpoints {
            speed: ("127.0.0.1".into(), socket.local_addr().unwrap().port()),
            regions: Vec::new(),
        }
    }

    fn test_net(endpoints: Endpoints, scale: &Scale) -> Outcome {
        let spec = Spec::from_names(&["net"], Default::default()).unwrap();
        let mut stages = Vec::new();
        let result = run_with(&spec, scale, endpoints, Tls::Plain, &AtomicBool::new(false), &mut |p| {
            if p.fraction == 1.0 {
                stages.push(p.stage);
            }
        })
        .unwrap();
        assert_eq!(stages, [Stage::NetDown, Stage::NetUp, Stage::Latency]);
        result
    }

    fn respond(socket: TcpStream, statuses: [u16; 2]) -> io::Result<()> {
        socket.set_nonblocking(false)?;
        let mut stream = BufReader::new(&socket);
        let mut writer = &socket;
        let mut line = String::new();
        loop {
            line.clear();
            if stream.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let upload = match line.as_str() {
                "GET /__down?bytes=25000000 HTTP/1.1\r\n" => false,
                "POST /__up HTTP/1.1\r\n" => true,
                _ => panic!("{line:?}"),
            };
            let mut headers = String::new();
            loop {
                let n = stream.read_line(&mut headers)?;
                if n == 0 {
                    return Ok(());
                }
                if n == 2 {
                    break;
                }
            }
            assert!(headers.contains("Connection: keep-alive\r\n"));
            if upload {
                assert!(headers.contains("Content-Length: 25000000\r\n"));
                let mut left = 25_000_000;
                let mut buf = [0; 65536];
                while left > 0 {
                    let n = stream.read(&mut buf[..left.min(65536)])?;
                    if n == 0 {
                        return Ok(());
                    }
                    assert!(buf[..n].iter().all(|b| *b == 0));
                    left -= n;
                }
            }
            let status = statuses[usize::from(upload)];
            let size = if upload || status != 200 { 2 } else { 25_000_000 };
            write!(writer, "HTTP/1.1 {status} Test\r\ncf-meta-ip: 192.0.2.1\r\ncOnTeNt-LeNgTh: {size}\r\n\r\n")?;
            if size == 2 {
                writer.write_all(b"OK")?;
            } else {
                io::copy(&mut io::repeat(0).take(size), &mut writer)?;
            }
        }
    }

    fn server(statuses: [u16; 2]) -> Outcome {
        server_with(&SMALL, |_, stream| respond(stream, statuses))
    }

    fn server_with(scale: &Scale, serve: impl Fn(usize, TcpStream) -> io::Result<()> + Sync) -> Outcome {
        let (result, connections) = serve_connections(scale, serve);
        assert_eq!(connections, 2 * scale.net_streams);
        result
    }

    fn serve_connections(scale: &Scale, serve: impl Fn(usize, TcpStream) -> io::Result<()> + Sync) -> (Outcome, usize) {
        let socket = listener();
        thread::scope(|scope| {
            let worker = scope.spawn(|| test_net(local(&socket), scale));
            let serve = &serve;
            let mut connections = 0;
            while !worker.is_finished() {
                if let Ok((stream, _)) = socket.accept() {
                    connections += 1;
                    scope.spawn(move || {
                        let _ = serve(connections, stream);
                    });
                } else {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            let result = worker.join().unwrap();
            (result, connections)
        })
    }

    #[test]
    fn first_byte_slower_than_the_io_timeout_still_counts() {
        let scale = Scale {
            net: Duration::from_secs(2),
            ..SMALL
        };
        let result = server_with(&scale, |_, stream| {
            thread::sleep(Duration::from_millis(800));
            respond(stream, [200, 200])
        });
        let Network::Measured { down_mbps, up_mbps, .. } = result.network else {
            panic!("{result:?}")
        };
        assert!(down_mbps.is_some_and(|n| n > 0.0), "{result:?}");
        assert!(up_mbps.is_some_and(|n| n > 0.0), "{result:?}");
    }

    #[test]
    fn one_failed_stream_keeps_the_others() {
        let result = server_with(&SMALL, |connection, stream| {
            if connection == 1 {
                return Ok(());
            }
            respond(stream, [200, 200])
        });
        let Network::Measured { down_mbps, down_fault, .. } = result.network else {
            panic!("{result:?}")
        };
        assert!(down_mbps.is_some_and(|n| n > 0.0), "{result:?}");
        assert_eq!(down_fault, None);
    }

    #[test]
    fn failed_and_silent_streams_cannot_score_zero() {
        let result = server_with(&SMALL, |i, socket| {
            if i == 1 {
                return Ok(());
            }
            if i <= SMALL.net_streams {
                thread::sleep(Duration::from_millis(700));
                return Ok(());
            }
            respond(socket, [200, 200])
        });
        let Network::Measured { down_mbps, down_fault, .. } = result.network else {
            panic!()
        };
        assert_eq!((down_mbps, down_fault), (None, Some(NetFault::Timeout)));
    }

    #[test]
    fn close_reconnects_and_keeps_success_before_rejection() {
        let scale = Scale { net_streams: 1, ..SMALL };
        let (result, count) = serve_connections(&scale, |i, mut stream| {
            stream.set_nonblocking(false)?;
            let mut request = BufReader::new(&stream);
            let mut line = String::new();
            request.read_line(&mut line)?;
            if line.starts_with("POST") {
                thread::sleep(Duration::from_millis(60));
                while request.read_line(&mut line)? > 2 {}
                io::copy(&mut request.take(25_000_000), &mut io::sink())?;
            }
            thread::sleep(Duration::from_millis(60));
            let status = if i <= 2 { 200 } else { 403 };
            write!(stream, "HTTP/1.1 {status} Test\r\nConnection: Close\r\nContent-Length: 4\r\n\r\ndata")
        });
        let Network::Measured {
            down_mbps, up_mbps, up_fault, ..
        } = result.network
        else {
            panic!()
        };
        let measured = (scale.net - scale.net / 10).as_secs_f64();
        assert_eq!(down_mbps, Some(8.0 * 8.0 / measured / 1e6), "{result:?}");
        assert_eq!(count, 4);
        assert_eq!((up_mbps, up_fault), (None, Some(NetFault::Http)));
    }

    #[test]
    fn download_and_upload_measure_positive_mbps() {
        let result = server([200, 200]);
        let Network::Measured {
            down_mbps,
            up_mbps,
            down_fault,
            up_fault,
            ..
        } = result.network
        else {
            panic!("{result:?}")
        };
        assert_eq!((down_fault, up_fault), (None, None));
        for score in [down_mbps, up_mbps] {
            assert!(score.is_some_and(|n| n.is_finite() && n > 0.0));
        }
    }

    #[test]
    fn latency_takes_the_median_of_three_connects() {
        assert_eq!(super::enabled::median([Some(2.04), Some(93.4), Some(1.1)]), Some(2.0));
        assert_eq!(super::enabled::median([Some(0.5), None, Some(1.1)]), Some(0.8));
        let socket = listener();
        let mut endpoints = local(&listener());
        let (host, port) = local(&socket).speed;
        endpoints.regions = vec![("cf".into(), host.clone(), port), ("eu".into(), host, endpoints.speed.1)];
        let Network::Measured { latency, .. } = test_net(endpoints, &SMALL).network else {
            panic!()
        };
        assert_eq!(latency[0].region, "cf");
        assert!(latency[0].ms.is_some_and(|ms| ms >= 0.0 && (ms * 10.0).fract() == 0.0));
        assert_eq!(latency[1], Latency { region: "eu".into(), ms: None });
    }

    #[test]
    fn unreachable_speed_host_fails_with_connect_and_latency_still_runs() {
        let socket = listener();
        let mut endpoints = local(&listener());
        endpoints.regions.push(("cf".into(), "127.0.0.1".into(), socket.local_addr().unwrap().port()));
        let Network::Measured {
            down_fault, up_fault, latency, ..
        } = test_net(endpoints, &SMALL).network
        else {
            panic!()
        };
        assert_eq!((down_fault, up_fault), (Some(NetFault::Connect), Some(NetFault::Connect)));
        assert!(latency[0].ms.is_some());
    }

    #[test]
    fn non_200_is_http_fault() {
        let Network::Measured {
            down_fault,
            up_fault,
            down_mbps,
            up_mbps,
            ..
        } = server([403, 403]).network
        else {
            panic!()
        };
        assert_eq!((down_fault, up_fault), (Some(NetFault::Http), Some(NetFault::Http)));
        assert_eq!((down_mbps, up_mbps), (None, None));
        let Network::Measured { down_fault, up_mbps, .. } = server([503, 200]).network else {
            panic!()
        };
        assert_eq!(down_fault, Some(NetFault::Http));
        assert!(up_mbps.is_some_and(|n| n > 0.0));
    }

    #[test]
    fn cancel_during_download_stops_within_a_second() {
        let socket = listener();
        let cancel = AtomicBool::new(false);
        let spec = Spec::from_names(&["net"], Default::default()).unwrap();
        thread::scope(|scope| {
            let worker = scope.spawn(|| run_with(&spec, &SMALL, local(&socket), Tls::Plain, &cancel, &mut |_| {}));
            let mut stream = loop {
                if let Ok((stream, _)) = socket.accept() {
                    break stream;
                }
                assert!(!worker.is_finished());
                thread::sleep(Duration::from_millis(1));
            };
            stream.set_nonblocking(false).unwrap();
            let mut request = [0; 3];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"GET");
            let start = Instant::now();
            cancel.store(true, Ordering::Relaxed);
            assert_eq!(worker.join().unwrap(), None);
            assert!(start.elapsed() < Duration::from_secs(1));
        });
    }

    #[test]
    fn net_not_asked_is_not_run() {
        let socket = listener();
        let spec = Spec::from_names(&["cpu"], Default::default()).unwrap();
        let result = run_with(
            &spec,
            &Scale { cpu: SMALL.cpu, ..Scale::FULL },
            local(&socket),
            Tls::Plain,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(result.network, Network::NotRun);
        assert_eq!(socket.accept().unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn response_headers_are_not_kept() {
        let result = server([200, 200]);
        assert!(matches!(
            result.network,
            Network::Measured {
                down_mbps: Some(_),
                up_mbps: Some(_),
                ..
            }
        ));
        let text = format!("{result:?}{}", encode_outcome(&result));
        assert!(!text.contains("cf-meta-ip") && !text.contains("192.0.2.1"));
    }

    #[test]
    fn webpki_config_builds_without_network() {
        let _: rustls::ClientConfig = super::http::webpki_config().unwrap();
    }

    #[test]
    #[ignore]
    fn live_cloudflare_smoke() {
        let spec = Spec::from_names(&["net"], Default::default()).unwrap();
        let mut endpoints = Endpoints::fixed();
        endpoints.regions.truncate(1);
        let result = run_with(&spec, &Scale::FULL, endpoints, Tls::Webpki, &AtomicBool::new(false), &mut |_| {}).unwrap();
        println!("{:?}", result.network);
        let Network::Measured {
            down_mbps: Some(down),
            up_mbps: Some(up),
            latency,
            ..
        } = &result.network
        else {
            panic!("{result:?}")
        };
        assert!(*down > 0.0 && *up > 0.0 && latency[0].ms.is_some());
    }
}
