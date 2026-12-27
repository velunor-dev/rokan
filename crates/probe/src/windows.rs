//! Windows chooses both the echo identifier and sequence. Match by event
//! instead. The system writes to the reply buffer until it signals the event,
//! and closing the handle does not promise an end to that. Requests still
//! waiting when the sockets are dropped go to a thread that outlives them. If
//! it cannot start they are leaked. One wait takes 64 events at most: one for
//! each echo and one that all connections share.
//! The end of a connection attempt comes as a network event with its error.
//! WSAPoll does not tell of a failed one before Windows 10 2004.
//! TCP_ICMP_ERROR_INFO returns SOCKADDR_INET, protocol, type and code.
//! Windows repeats a refused connection for two seconds unless it is told not
//! to repeat the SYN. Systems before Windows 10 1709 may not know that value.
use super::{
    Link, Reply,
    pinger::Wire,
    trace::{Answer, Shot, Trace},
    verdict,
};
use rokan_collect::route::{RouteFault, RouteMethod};
use std::{
    io,
    mem::{ManuallyDrop, zeroed},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream},
    os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, FromRawSocket, OwnedHandle},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, NetworkManagement::IpHelper::*, Networking::WinSock::*, System::Threading::*};

const ECHOES: usize = 60;

struct Echo {
    seq: u16,
    ip: IpAddr,
    event: OwnedHandle,
    buffer: Box<[u64; 64]>,
}

struct Connection {
    seq: u16,
    ip: IpAddr,
    stream: TcpStream,
}

pub struct Sockets {
    icmp: [HANDLE; 2],
    echoes: Vec<Echo>,
    connections: Vec<Connection>,
    connected: Option<OwnedHandle>,
}

impl Drop for Sockets {
    fn drop(&mut self) {
        if self.icmp.iter().all(|handle| handle.is_null()) {
            return;
        }
        let handles = self.icmp.map(|handle| handle as usize);
        let echoes = ManuallyDrop::new(std::mem::take(&mut self.echoes));
        let _ = std::thread::Builder::new().spawn(move || {
            for echo in echoes.iter() {
                if unsafe { WaitForSingleObject(echo.event.as_raw_handle(), INFINITE) } != WAIT_OBJECT_0 {
                    return;
                }
            }
            for handle in handles.into_iter().filter(|handle| *handle != 0) {
                unsafe { IcmpCloseHandle(handle as _) };
            }
            drop(ManuallyDrop::into_inner(echoes));
        });
    }
}

fn event() -> Result<OwnedHandle, RouteFault> {
    let raw = unsafe { CreateEventW(null(), 1, 0, null()) };
    if raw.is_null() {
        return Err(fault(unsafe { GetLastError() }));
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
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

impl Sockets {
    pub fn new() -> Self {
        Self {
            icmp: [null_mut(); 2],
            echoes: Vec::new(),
            connections: Vec::new(),
            connected: None,
        }
    }
    fn open(&mut self, ip: IpAddr, method: RouteMethod) -> Result<(), RouteFault> {
        if method != RouteMethod::Icmp {
            static INIT: std::sync::Once = std::sync::Once::new();
            INIT.call_once(|| {
                let _ = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0));
            });
            if self.connected.is_none() {
                self.connected = Some(event()?);
            }
            return Ok(());
        }
        let icmp = &mut self.icmp[usize::from(ip.is_ipv6())];
        if icmp.is_null() {
            let handle = unsafe { if ip.is_ipv4() { IcmpCreateFile() } else { Icmp6CreateFile() } };
            if handle == INVALID_HANDLE_VALUE {
                return Err(fault(unsafe { GetLastError() }));
            }
            *icmp = handle;
        }
        Ok(())
    }
    fn shoot(&mut self, ip: IpAddr, method: RouteMethod, shot: Shot) -> Result<bool, RouteFault> {
        self.open(ip, method)?;
        match method {
            RouteMethod::Icmp => self.echo(ip, shot),
            RouteMethod::Tcp { port } => self.connect(ip, port, shot).map(|()| true),
        }
    }
    fn echo(&mut self, ip: IpAddr, shot: Shot) -> Result<bool, RouteFault> {
        if self.echoes.len() == ECHOES {
            return Ok(false);
        }
        let event = event()?;
        let raw = event.as_raw_handle();
        let icmp = self.icmp[usize::from(ip.is_ipv6())];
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
            match ip {
                IpAddr::V4(ip) => IcmpSendEcho2(icmp, raw, None, null(), u32::from_ne_bytes(ip.octets()), null(), 0, &options, ptr, len, 2000),
                IpAddr::V6(ip) => Icmp6SendEcho2(
                    icmp,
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
        self.echoes.push(Echo {
            seq: shot.seq,
            ip,
            event,
            buffer,
        });
        Ok(true)
    }
    fn connect(&mut self, ip: IpAddr, port: u16, shot: Shot) -> Result<(), RouteFault> {
        let (af, level, opt) = if ip.is_ipv4() {
            (AF_INET, IPPROTO_IP, IP_TTL)
        } else {
            (AF_INET6, IPPROTO_IPV6, IPV6_UNICAST_HOPS)
        };
        let fd = unsafe { WSASocketW(af.into(), SOCK_STREAM, IPPROTO_TCP, null(), 0, WSA_FLAG_NO_HANDLE_INHERIT | WSA_FLAG_OVERLAPPED) };
        if fd == INVALID_SOCKET {
            return Err(fault(unsafe { WSAGetLastError() } as u32));
        }
        let stream = unsafe { TcpStream::from_raw_socket(fd as _) };
        let connected = self.connected.as_ref().map_or(null_mut(), AsRawHandle::as_raw_handle);
        if unsafe { WSAEventSelect(fd, connected as WSAEVENT, FD_CONNECT as i32) } != 0 {
            return Err(RouteFault::Network);
        }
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
        let result = match ip {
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
            if code != WSAEWOULDBLOCK {
                return Err(fault(code as u32));
            }
        }
        self.connections.push(Connection { seq: shot.seq, ip, stream });
        Ok(())
    }
    fn receive(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        let mut events: Vec<_> = self.echoes.iter().map(|echo| echo.event.as_raw_handle()).collect();
        events.extend(self.connected.as_ref().map(AsRawHandle::as_raw_handle));
        if events.is_empty() {
            std::thread::sleep(wait);
            return Ok(Vec::new());
        }
        let ms = wait.as_micros().div_ceil(1000) as u32;
        if unsafe { WaitForMultipleObjects(events.len() as _, events.as_ptr(), 0, ms) } == WAIT_FAILED {
            return Err(RouteFault::Network);
        }
        let now = Instant::now();
        let ended = |echo: &mut Echo| unsafe { WaitForSingleObject(echo.event.as_raw_handle(), 0) == WAIT_OBJECT_0 };
        let mut replies: Vec<_> = self
            .echoes
            .extract_if(.., ended)
            .filter_map(parse)
            .map(|(seq, from, what)| (seq, from, what, now))
            .collect();
        if let Some(connected) = &self.connected {
            unsafe { ResetEvent(connected.as_raw_handle()) };
        }
        for i in (0..self.connections.len()).rev() {
            let fd = self.connections[i].stream.as_raw_socket() as SOCKET;
            let mut told: WSANETWORKEVENTS = unsafe { zeroed() };
            if unsafe { WSAEnumNetworkEvents(fd, WSA_INVALID_EVENT, &mut told) } != 0 {
                return Err(RouteFault::Network);
            }
            if told.lNetworkEvents & FD_CONNECT as i32 == 0 {
                continue;
            }
            let icmp = icmp_error(fd);
            let Connection { seq, ip, .. } = self.connections.swap_remove(i);
            let code = told.iErrorCode[FD_CONNECT_BIT as usize];
            let error = (code != 0).then(|| io::Error::from_raw_os_error(code).kind());
            replies.extend(verdict::connection(ip, error, icmp).map(|(from, what)| (seq, from, what, now)));
        }
        Ok(replies)
    }
}

fn parse(mut echo: Echo) -> Option<(u16, IpAddr, Answer)> {
    let ptr = echo.buffer.as_mut_ptr();
    let len = size_of_val(&*echo.buffer) as u32;
    let (from, status) = unsafe {
        if echo.ip.is_ipv4() {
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
        IP_SUCCESS if from == echo.ip => Answer::Arrived,
        IP_TTL_EXPIRED_TRANSIT => Answer::Hop,
        IP_DEST_NET_UNREACHABLE..=IP_DEST_PORT_UNREACHABLE | IP_DEST_UNREACHABLE => Answer::Blocked,
        _ => return None,
    };
    Some((echo.seq, from, what))
}

impl Wire for Sockets {
    fn send(&mut self, ip: IpAddr, method: RouteMethod, shot: Shot) -> Result<(), RouteFault> {
        self.shoot(ip, method, shot)?.then_some(()).ok_or(RouteFault::Network)
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        self.receive(wait)
    }
    fn retain(&mut self, keep: impl Fn(u16) -> bool) {
        self.connections.retain(|connection| keep(connection.seq));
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
        self.sockets.shoot(self.ip, self.method, shot)
    }
    fn wait(&mut self, wait: Duration) -> Result<Vec<Reply>, RouteFault> {
        self.sockets.receive(wait)
    }
    fn retain(&mut self, trace: &Trace) {
        self.sockets.retain(|seq| trace.pending(seq));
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
