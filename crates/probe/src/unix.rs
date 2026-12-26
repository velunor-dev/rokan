//! Linux associates ICMP errors with the TCP socket. On macOS the ICMP
//! datagram socket hears all runs, including errors for failed connects.
//! The failure can precede the datagram: keep the port until expiry, and
//! believe a refusal only when no datagram has followed it.
//! Finished connections go first, and one call reads a limited number of
//! datagrams, so those of others cannot hold up a run.
//!
//! One set of sockets serves any number of targets: a datagram counts for the
//! shot whose target and number it names. The number is the sequence of an echo or the local port
//! of a connection. Sockets that failed are opened again for the next shot.
use super::{
    Link, Reply, packet,
    pinger::Wire,
    trace::{Answer, Shot, Trace},
    verdict,
};
use rokan_collect::route::{RouteFault, RouteMethod};
use std::{
    io,
    net::{IpAddr, TcpStream, UdpSocket},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::atomic::{AtomicU16, Ordering},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod linux;

fn fault(e: io::Error) -> RouteFault {
    if e.kind() == io::ErrorKind::PermissionDenied {
        RouteFault::Denied
    } else {
        RouteFault::Network
    }
}

fn check(result: i32) -> Result<i32, RouteFault> {
    if result < 0 { Err(fault(io::Error::last_os_error())) } else { Ok(result) }
}

fn socket(ip: IpAddr, kind: i32, proto: i32) -> Result<OwnedFd, RouteFault> {
    let family = if ip.is_ipv4() { libc::AF_INET } else { libc::AF_INET6 };
    unsafe {
        let fd = OwnedFd::from_raw_fd(check(libc::socket(family, kind, proto))?);
        check(libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC))?;
        check(libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK))?;
        Ok(fd)
    }
}

fn set(fd: RawFd, level: i32, option: i32, value: i32) -> Result<(), RouteFault> {
    check(unsafe { libc::setsockopt(fd, level, option, (&raw const value).cast(), size_of_val(&value) as _) })?;
    Ok(())
}

fn ttl(fd: RawFd, ip: IpAddr, n: u8) -> Result<(), RouteFault> {
    if ip.is_ipv4() {
        set(fd, libc::IPPROTO_IP, libc::IP_TTL, n.into())
    } else {
        set(fd, libc::IPPROTO_IPV6, libc::IPV6_UNICAST_HOPS, n.into())
    }
}

struct Pending {
    seq: u16,
    ip: IpAddr,
    method: RouteMethod,
    number: u16,
    stream: Option<TcpStream>,
    refused: Option<Instant>,
}

const GRACE: Duration = Duration::from_millis(5);

pub struct Sockets {
    id: u16,
    icmp: [Option<UdpSocket>; 2],
    pending: Vec<Pending>,
}

impl Sockets {
    pub fn new() -> Self {
        static ID: AtomicU16 = AtomicU16::new(1);
        Self {
            id: ID.fetch_add(1, Ordering::Relaxed) ^ std::process::id() as u16,
            icmp: [None, None],
            pending: Vec::new(),
        }
    }
    fn open(&mut self, ip: IpAddr, method: RouteMethod) -> Result<(), RouteFault> {
        let icmp = &mut self.icmp[usize::from(ip.is_ipv6())];
        if icmp.is_none() && (method == RouteMethod::Icmp || cfg!(target_os = "macos")) {
            let proto = if ip.is_ipv4() { libc::IPPROTO_ICMP } else { libc::IPPROTO_ICMPV6 };
            let kind = if cfg!(target_os = "linux") { libc::SOCK_RAW } else { libc::SOCK_DGRAM };
            *icmp = Some(UdpSocket::from(socket(ip, kind, proto)?));
        }
        Ok(())
    }
    fn receive(&mut self, mut wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        if self.pending.iter().any(|p| p.refused.is_some()) {
            wait = wait.min(GRACE);
        }
        let mut fds: Vec<_> = self
            .pending
            .iter()
            .map(|p| libc::pollfd {
                fd: p.stream.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLOUT,
                revents: 0,
            })
            .collect();
        for sock in self.icmp.iter().flatten() {
            fds.push(libc::pollfd {
                fd: sock.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, wait.as_micros().div_ceil(1000) as _) };
        if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(RouteFault::Network);
        }
        let now = Instant::now();
        let mut replies = Vec::new();
        for (p, _) in self.pending.iter_mut().zip(&fds).filter(|(_, fd)| fd.revents != 0) {
            let Some(stream) = p.stream.take() else { continue };
            let error = verdict::error(&stream).map_err(fault)?;
            #[cfg(target_os = "linux")]
            let icmp = linux::offender(stream.as_raw_fd(), p.ip.is_ipv6());
            #[cfg(not(target_os = "linux"))]
            let icmp = None;
            if cfg!(target_os = "macos") && error == Some(io::ErrorKind::ConnectionRefused) {
                p.refused = Some(now);
            } else {
                replies.extend(verdict::connection(p.ip, error, icmp).map(|(from, answer)| (p.seq, from, answer, now)));
            }
        }
        for sock in self.icmp.iter().flatten() {
            let mut bytes = [0; 2048];
            for _ in 0..1024 {
                let (len, from) = match sock.recv_from(&mut bytes) {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) => return Err(fault(e)),
                };
                let from = from.ip();
                replies.extend(self.pending.iter().find_map(|p| {
                    let (number, answer) = packet::parse(&bytes[..len], from, p.ip, p.method, self.id)?;
                    (number == p.number).then_some((p.seq, from, answer, now))
                }));
            }
        }
        for p in &self.pending {
            if let Some(at) = p.refused.filter(|at| *at + GRACE <= now) {
                replies.push((p.seq, p.ip, Answer::Refused, at));
            }
        }
        Ok(replies)
    }
}

impl Wire for Sockets {
    fn send(&mut self, ip: IpAddr, method: RouteMethod, shot: Shot) -> Result<(), RouteFault> {
        self.open(ip, method)?;
        let mut pending = Pending {
            seq: shot.seq,
            ip,
            method,
            number: shot.seq,
            stream: None,
            refused: None,
        };
        let RouteMethod::Tcp { port } = method else {
            let sock = self.icmp[usize::from(ip.is_ipv6())].as_ref().unwrap();
            ttl(sock.as_raw_fd(), ip, shot.ttl)?;
            sock.send_to(&packet::echo(ip.is_ipv6(), self.id, shot.seq), (ip, 0)).map_err(fault)?;
            self.pending.push(pending);
            return Ok(());
        };
        let stream = TcpStream::from(socket(ip, libc::SOCK_STREAM, 0)?);
        let fd = stream.as_raw_fd();
        ttl(fd, ip, shot.ttl)?;
        #[cfg(target_os = "linux")]
        linux::enable(fd, ip.is_ipv6())?;
        let result = match ip {
            IpAddr::V4(ip) => {
                let mut addr: libc::sockaddr_in = unsafe { std::mem::zeroed() };
                addr.sin_family = libc::AF_INET as _;
                addr.sin_addr.s_addr = u32::from_ne_bytes(ip.octets());
                addr.sin_port = port.to_be();
                unsafe { libc::connect(fd, (&raw const addr).cast(), size_of_val(&addr) as _) }
            }
            IpAddr::V6(ip) => {
                let mut addr: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
                addr.sin6_family = libc::AF_INET6 as _;
                addr.sin6_addr.s6_addr = ip.octets();
                addr.sin6_port = port.to_be();
                unsafe { libc::connect(fd, (&raw const addr).cast(), size_of_val(&addr) as _) }
            }
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            if !matches!(error.raw_os_error(), Some(libc::EINPROGRESS | libc::ECONNREFUSED)) {
                return Err(fault(error));
            }
        }
        pending.number = stream.local_addr().map_or(0, |addr| addr.port());
        pending.stream = Some(stream);
        self.pending.push(pending);
        Ok(())
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        let replies = self.receive(wait);
        if replies.is_err() {
            self.icmp = [None, None];
        }
        replies
    }
    fn retain(&mut self, keep: impl Fn(u16) -> bool) {
        self.pending.retain(|p| keep(p.seq));
    }
}

pub struct Transport {
    ip: IpAddr,
    method: RouteMethod,
    sockets: Sockets,
}

impl Transport {
    pub fn new(ip: IpAddr, method: RouteMethod) -> Result<Self, RouteFault> {
        let mut sockets = Sockets::new();
        sockets.open(ip, method)?;
        Ok(Self { ip, method, sockets })
    }
}

impl Link for Transport {
    fn send(&mut self, shot: Shot) -> Result<bool, RouteFault> {
        self.sockets.send(self.ip, self.method, shot).map(|()| true)
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        self.sockets.wait(wait)
    }
    fn retain(&mut self, trace: &Trace) {
        self.sockets.retain(|seq| trace.pending(seq));
    }
}
