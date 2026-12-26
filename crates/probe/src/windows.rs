//! Windows chooses both the echo identifier and sequence. Match by event
//! instead. The system writes to the reply buffer until it signals the event,
//! and closing the handle does not promise an end to that. Requests still
//! waiting at the end of a run go to a thread that outlives them. If it cannot
//! start they are leaked. One wait takes 64 events at most.
//! TCP_ICMP_ERROR_INFO returns SOCKADDR_INET, protocol, type and code.
//! Windows repeats a refused connection for two seconds unless it is told not
//! to repeat the SYN. Systems before Windows 10 1709 may not know that value.
use super::{
    Link, Reply,
    trace::{Answer, Shot, Trace},
    verdict,
};
use rokan_collect::route::{RouteFault, RouteMethod};
use std::{
    mem::ManuallyDrop,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream},
    os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, FromRawSocket, OwnedHandle},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, NetworkManagement::IpHelper::*, Networking::WinSock::*, System::Threading::*};

const ECHOES: usize = 60;

struct Echo {
    seq: u16,
    event: OwnedHandle,
    buffer: Box<[u64; 64]>,
}

pub struct Transport {
    ip: IpAddr,
    method: RouteMethod,
    handle: HANDLE,
    echoes: Vec<Echo>,
    tcp: Vec<(u16, TcpStream)>,
}
impl Drop for Transport {
    fn drop(&mut self) {
        if self.handle.is_null() {
            return;
        }
        let handle = self.handle as usize;
        let echoes = ManuallyDrop::new(std::mem::take(&mut self.echoes));
        let _ = std::thread::Builder::new().spawn(move || {
            for echo in echoes.iter() {
                if unsafe { WaitForSingleObject(echo.event.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0 {
                    return;
                }
            }
            unsafe { IcmpCloseHandle(handle as _) };
            drop(ManuallyDrop::into_inner(echoes));
        });
    }
}

fn fault(code: u32) -> RouteFault {
    if code == ERROR_ACCESS_DENIED || code == WSAEACCES as u32 {
        RouteFault::Denied
    } else {
        RouteFault::Network
    }
}

fn v6_addr(ip: Ipv6Addr, port: u16) -> SOCKADDR_IN6 {
    SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_port: port.to_be(),
        sin6_flowinfo: 0,
        sin6_addr: IN6_ADDR {
            u: IN6_ADDR_0 { Byte: ip.octets() },
        },
        Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: 0 },
    }
}

impl Transport {
    pub fn new(ip: IpAddr, method: RouteMethod) -> Result<Self, RouteFault> {
        let handle = if method == RouteMethod::Icmp {
            let handle = unsafe { if ip.is_ipv4() { IcmpCreateFile() } else { Icmp6CreateFile() } };
            if handle == INVALID_HANDLE_VALUE {
                return Err(fault(unsafe { GetLastError() }));
            }
            handle
        } else {
            static INIT: std::sync::Once = std::sync::Once::new();
            INIT.call_once(|| {
                let _ = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0));
            });
            null_mut()
        };
        Ok(Self {
            ip,
            method,
            handle,
            echoes: Vec::new(),
            tcp: Vec::new(),
        })
    }
    fn echo(&mut self, shot: Shot) -> Result<bool, RouteFault> {
        if self.echoes.len() == ECHOES {
            return Ok(false);
        }
        let raw = unsafe { CreateEventW(null(), 1, 0, null()) };
        if raw.is_null() {
            return Err(fault(unsafe { GetLastError() }));
        }
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut buffer = Box::new([0u64; 64]);
        let ptr = buffer.as_mut_ptr().cast();
        let len = size_of_val(&*buffer) as u32;
        let options = IP_OPTION_INFORMATION {
            Ttl: shot.ttl,
            Tos: 0,
            Flags: 0,
            OptionsSize: 0,
            OptionsData: null_mut(),
        };
        let sent = unsafe {
            match self.ip {
                IpAddr::V4(ip) => IcmpSendEcho2(
                    self.handle,
                    raw,
                    None,
                    null(),
                    u32::from_ne_bytes(ip.octets()),
                    null(),
                    0,
                    &options,
                    ptr,
                    len,
                    2000,
                ),
                IpAddr::V6(ip) => Icmp6SendEcho2(
                    self.handle,
                    raw,
                    None,
                    null(),
                    &v6_addr(Ipv6Addr::UNSPECIFIED, 0),
                    &v6_addr(ip, 0),
                    null(),
                    0,
                    &options,
                    ptr,
                    len,
                    2000,
                ),
            }
        };
        let code = if sent == 0 { unsafe { GetLastError() } } else { sent };
        if code != ERROR_IO_PENDING {
            if sent == 0 {
                return Err(fault(code));
            }
            unsafe { SetEvent(raw) };
        }
        self.echoes.push(Echo { seq: shot.seq, event, buffer });
        Ok(true)
    }
    fn finished(&mut self, ms: u32) -> Result<Option<Echo>, RouteFault> {
        let events: Vec<_> = self.echoes.iter().map(|e| e.event.as_raw_handle()).collect();
        match unsafe { WaitForMultipleObjects(events.len() as _, events.as_ptr(), 0, ms) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_FAILED => Err(RouteFault::Network),
            index => Ok(Some(self.echoes.swap_remove(index as usize))),
        }
    }
    fn parse(&self, mut echo: Echo) -> Option<(u16, IpAddr, Answer)> {
        let ptr = echo.buffer.as_mut_ptr();
        let len = size_of_val(&*echo.buffer) as u32;
        let (from, status) = unsafe {
            if self.ip.is_ipv4() {
                if IcmpParseReplies(ptr.cast(), len) == 0 {
                    return None;
                }
                let reply = &*ptr.cast::<ICMP_ECHO_REPLY>();
                (IpAddr::from(reply.Address.to_ne_bytes()), reply.Status)
            } else {
                if Icmp6ParseReplies(ptr.cast(), len) == 0 {
                    return None;
                }
                let reply = &*ptr.cast::<ICMPV6_ECHO_REPLY_LH>();
                (IpAddr::V6(Ipv6Addr::from(reply.Address.sin6_addr.map(u16::from_be))), reply.Status)
            }
        };
        let what = match status {
            IP_SUCCESS if from == self.ip => Answer::Arrived,
            IP_TTL_EXPIRED_TRANSIT => Answer::Hop,
            IP_DEST_NET_UNREACHABLE..=IP_DEST_PORT_UNREACHABLE | IP_DEST_UNREACHABLE => Answer::Blocked,
            _ => return None,
        };
        Some((echo.seq, from, what))
    }
}

impl Link for Transport {
    fn retain(&mut self, trace: &Trace) {
        self.tcp.retain(|(seq, _)| trace.pending(*seq));
    }
    fn send(&mut self, shot: Shot) -> Result<bool, RouteFault> {
        let RouteMethod::Tcp { port } = self.method else { return self.echo(shot) };
        let (af, level, opt) = if self.ip.is_ipv4() {
            (AF_INET, IPPROTO_IP, IP_TTL)
        } else {
            (AF_INET6, IPPROTO_IPV6, IPV6_UNICAST_HOPS)
        };
        let fd = unsafe { WSASocketW(af.into(), SOCK_STREAM, IPPROTO_TCP, null(), 0, WSA_FLAG_NO_HANDLE_INHERIT | WSA_FLAG_OVERLAPPED) };
        if fd == INVALID_SOCKET {
            return Err(fault(unsafe { WSAGetLastError() } as u32));
        }
        let stream = unsafe { TcpStream::from_raw_socket(fd as _) };
        stream.set_nonblocking(true).map_err(|_| RouteFault::Network)?;
        for (level, name, value) in [(level, opt, u32::from(shot.ttl)), (IPPROTO_TCP, TCP_FAIL_CONNECT_ON_ICMP_ERROR, 1)] {
            if unsafe { setsockopt(fd, level, name, (&raw const value).cast(), 4) } != 0 {
                return Err(RouteFault::Denied);
            }
        }
        let rto = TCP_INITIAL_RTO_PARAMETERS {
            Rtt: u16::MAX,
            MaxSynRetransmissions: TCP_INITIAL_RTO_NO_SYN_RETRANSMISSIONS as u8,
        };
        let mut returned = 0;
        unsafe {
            WSAIoctl(
                fd,
                SIO_TCP_INITIAL_RTO,
                (&raw const rto).cast(),
                size_of_val(&rto) as u32,
                null_mut(),
                0,
                &mut returned,
                null_mut(),
                None,
            )
        };
        let result = match self.ip {
            IpAddr::V4(ip) => {
                let addr = SOCKADDR_IN {
                    sin_family: AF_INET,
                    sin_port: port.to_be(),
                    sin_addr: IN_ADDR {
                        S_un: IN_ADDR_0 {
                            S_addr: u32::from_ne_bytes(ip.octets()),
                        },
                    },
                    sin_zero: [0; 8],
                };
                unsafe { connect(fd, (&raw const addr).cast(), size_of_val(&addr) as _) }
            }
            IpAddr::V6(ip) => {
                let addr = v6_addr(ip, port);
                unsafe { connect(fd, (&raw const addr).cast(), size_of_val(&addr) as _) }
            }
        };
        if result != 0 {
            let code = unsafe { WSAGetLastError() };
            if !matches!(code, WSAEWOULDBLOCK | WSAECONNREFUSED) {
                return Err(fault(code as u32));
            }
        }
        self.tcp.push((shot.seq, stream));
        Ok(true)
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        let mut ms = wait.as_micros().div_ceil(1000) as u32;
        let mut replies = Vec::new();
        if self.tcp.is_empty() && self.echoes.is_empty() {
            std::thread::sleep(wait);
        }
        while !self.echoes.is_empty()
            && let Some(echo) = self.finished(ms)?
        {
            replies.extend(self.parse(echo).map(|(seq, from, what)| (seq, from, what, Instant::now())));
            ms = 0;
        }
        if self.tcp.is_empty() {
            return Ok(replies);
        }
        let mut fds: Vec<_> = self
            .tcp
            .iter()
            .map(|(_, s)| WSAPOLLFD {
                fd: s.as_raw_socket() as _,
                events: POLLWRNORM,
                revents: 0,
            })
            .collect();
        if unsafe { WSAPoll(fds.as_mut_ptr(), fds.len() as _, ms as i32) } == SOCKET_ERROR {
            return Err(RouteFault::Network);
        }
        let now = Instant::now();
        for i in (0..fds.len()).rev().filter(|&i| fds[i].revents != 0) {
            let (seq, stream) = self.tcp.swap_remove(i);
            let icmp = icmp_error(fds[i].fd);
            let error = verdict::error(&stream).map_err(|_| RouteFault::Network)?;
            replies.extend(verdict::connection(self.ip, error, icmp).map(|(from, what)| (seq, from, what, now)));
        }
        Ok(replies)
    }
}

fn icmp_error(fd: SOCKET) -> Option<(IpAddr, Answer)> {
    let mut info = [0u8; 36];
    let mut len = 36;
    if unsafe { getsockopt(fd, IPPROTO_TCP, TCP_ICMP_ERROR_INFO, info.as_mut_ptr(), &mut len) } != 0 || len < 36 {
        return None;
    }
    let from = match u16::from_ne_bytes([info[0], info[1]]) {
        AF_INET => IpAddr::from(<[u8; 4]>::try_from(&info[4..8]).unwrap()),
        AF_INET6 => IpAddr::from(<[u8; 16]>::try_from(&info[8..24]).unwrap()),
        _ => return None,
    };
    Some((from, verdict::icmp(from.is_ipv6(), info[32], info[33])?))
}
