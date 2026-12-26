//! UDP ports, which exist only over QUIC. A packet travels as unreliable datagrams, each with a header of 14 bytes:
//! rule (u32), flow (u32), packet (u32), part (u8), parts (u8), big endian, then a part of the payload.
//!
//! The entry gives each visitor address a flow number, beginning at a random one, so that the numbers of a restarted
//! entry do not meet the flows that the exit still holds. The exit has a socket per flow, so the target sees each
//! visitor apart. A flow ends on each side when it has been silent for a while. One that begins again at the exit keeps
//! its number, so the exit numbers the packets of all flows together: parts of an old answer never fit a new one.
//!
//! Nothing here waits: what a socket or the connection cannot take now is lost, as UDP packets are.
//! Parts are of one size but for the last, so a part that would make a packet larger than UDP over IPv4 allows is
//! dropped on arrival, and a part that has to wait is copied, because quinn's pieces share the memory of everything
//! that arrived with them. Together this bounds what a peer can make us hold. IPv6 allows packets that are 20 bytes
//! larger; those are dropped whole.
//!
//! The entry's socket is bound to all addresses. quinn-udp reports which one a visitor used, and the reply leaves from
//! there. It also forbids fragments, which its own use needs and a relayed packet must not have, so that is undone.
//! UDP has no answer like the one of a stream, so the entry asks once per connection, and again while the rule is
//! unknown, with an empty stream for the rule. An exit without an address changes between 127.0.0.1 and ::1 whenever
//! the target refuses a packet; that packet is lost.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::{self, IoSliceMut};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::AsRawFd;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{BufMut, Bytes, BytesMut};
use quinn::Connection;
use quinn::udp::{RecvMeta, Transmit, UdpSocketState};
use rokan_collect::tunnel::{Protocol, RuleFault, Side};
use socket2::SockRef;
use tokio::io::Interest;
use tokio::net::UdpSocket;
use tokio::sync::Notify;
use tokio::task::consume_budget;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};

use crate::rules::{self, Link, Live, Place};
use crate::{Limits, Shared, lock, random, tcp};

const HEADER: usize = 14;
const LARGEST: usize = 65507;

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = RefCell::new(vec![0; 65535]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
    rule: u32,
    flow: u32,
    packet: u32,
    part: u8,
    parts: u8,
}

impl Header {
    fn read(datagram: &[u8]) -> Option<Self> {
        let (bytes, _) = datagram.split_first_chunk::<HEADER>()?;
        let [r0, r1, r2, r3, f0, f1, f2, f3, p0, p1, p2, p3, part, parts] = *bytes;
        (part < parts).then_some(Self {
            rule: u32::from_be_bytes([r0, r1, r2, r3]),
            flow: u32::from_be_bytes([f0, f1, f2, f3]),
            packet: u32::from_be_bytes([p0, p1, p2, p3]),
            part,
            parts,
        })
    }

    fn with(self, payload: &[u8]) -> Bytes {
        let mut datagram = BytesMut::with_capacity(HEADER + payload.len());
        datagram.put_u32(self.rule);
        datagram.put_u32(self.flow);
        datagram.put_u32(self.packet);
        datagram.put_u8(self.part);
        datagram.put_u8(self.parts);
        datagram.put_slice(payload);
        datagram.freeze()
    }
}

pub(crate) struct Packet {
    rule: u32,
    flow: u32,
    pub payload: Bytes,
}

struct Partial {
    header: Header,
    since: Instant,
    parts: Vec<Option<Bytes>>,
}

pub(crate) struct Parts {
    partial: VecDeque<Partial>,
    most: usize,
    life: Duration,
}

impl Parts {
    pub fn new(limits: &Limits) -> Self {
        Self {
            partial: VecDeque::new(),
            most: limits.partial,
            life: limits.partial_life,
        }
    }

    pub fn take(&mut self, datagram: Bytes) -> Option<Packet> {
        let header = Header::read(&datagram)?;
        let payload = datagram.slice(HEADER..);
        let Header { rule, flow, packet, .. } = header;
        if header.parts == 1 {
            return Some(Packet { rule, flow, payload });
        }
        if payload.len() * usize::from(header.parts - 1) > LARGEST {
            return None;
        }
        let now = Instant::now();
        let life = self.life;
        self.partial.retain(|old| now - old.since < life);
        let same = |old: &Partial| (old.header.rule, old.header.flow, old.header.packet, old.header.parts) == (rule, flow, packet, header.parts);
        let index = self.partial.iter().rposition(same).unwrap_or_else(|| {
            if self.partial.len() == self.most {
                self.partial.pop_front();
            }
            self.partial.push_back(Partial {
                header,
                since: now,
                parts: vec![None; usize::from(header.parts)],
            });
            self.partial.len() - 1
        });
        let parts = &mut self.partial[index].parts;
        parts[usize::from(header.part)].get_or_insert_with(|| Bytes::copy_from_slice(&payload));
        let size = parts.iter().try_fold(0, |size, part| Some(size + part.as_ref()?.len()))?;
        let whole = self.partial.remove(index)?;
        let mut payload = BytesMut::with_capacity(size);
        whole.parts.into_iter().flatten().for_each(|part| payload.put(part));
        (size <= LARGEST).then(|| Packet {
            rule,
            flow,
            payload: payload.freeze(),
        })
    }
}

fn send(connection: &Connection, rule: u32, flow: u32, packet: u32, payload: &[u8]) {
    let Some(room) = connection
        .max_datagram_size()
        .and_then(|most| most.checked_sub(HEADER))
        .filter(|room| *room > 0)
    else {
        return;
    };
    let Ok(parts) = u8::try_from(payload.len().div_ceil(room).max(1)) else {
        return;
    };
    for part in 0..parts {
        let from = usize::from(part) * room;
        let header = Header {
            rule,
            flow,
            packet,
            part,
            parts,
        };
        if connection.send_datagram(header.with(&payload[from..payload.len().min(from + room)])).is_err() {
            return;
        }
    }
}

pub(crate) fn deliver(shared: &Arc<Shared>, link: &Arc<Link>, packet: &Packet) {
    let Some(live) = link.rule(packet.rule).filter(|live| live.rule.protocol == Protocol::Udp) else {
        return;
    };
    match live.rule.side {
        Side::Entry { .. } => {
            let entry = lock(&live.entry).clone();
            if entry.is_some_and(|entry| entry.reply(packet, &live)) {
                live.received(packet.payload.len());
            }
        }
        Side::Exit { address, port } => {
            let flow = lock(&live.flows).get(&packet.flow).cloned();
            let Some(flow) = flow.or_else(|| Flow::begin(shared, link, &live, packet.flow, address, port)) else {
                return;
            };
            *lock(&flow.last) = Instant::now();
            match SockRef::from(&flow.socket).send(&packet.payload) {
                Ok(sent) => live.received(sent),
                Err(error) => flow.failed(&error, &live),
            }
        }
    }
}

struct Visitor {
    address: SocketAddr,
    local: Option<IpAddr>,
    last: Instant,
    packet: u32,
    _place: Place,
}

#[derive(Default)]
struct Visitors {
    flows: HashMap<u32, Visitor>,
    numbers: HashMap<SocketAddr, u32>,
    next: u32,
}

pub(crate) struct Entry {
    socket: UdpSocket,
    state: UdpSocketState,
    visitors: Mutex<Visitors>,
}

impl Entry {
    pub fn open(port: u16) -> io::Result<Self> {
        let socket = tcp::datagrams(port)?;
        let state = UdpSocketState::new((&socket).into())?;
        allow_fragments(&socket);
        Ok(Self {
            socket: UdpSocket::from_std(socket)?,
            state,
            visitors: Mutex::new(Visitors {
                next: random(),
                ..Visitors::default()
            }),
        })
    }

    /// Passes the visitors' packets on. The caller ends this task with the rule.
    pub async fn serve(&self, shared: &Arc<Shared>, link: &Arc<Link>, live: &Arc<Live>) {
        let limits = &shared.limits;
        let mut buffer = vec![0; 64 << 10];
        let mut sweep = interval(limits.flow / 20);
        sweep.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut asked = None;
        loop {
            let mut meta = [RecvMeta::default()];
            let received = tokio::select! {
                _ = sweep.tick() => {
                    self.sweep(limits.flow);
                    continue;
                }
                received = self.socket.async_io(Interest::READABLE, || {
                    self.state.recv((&self.socket).into(), &mut [IoSliceMut::new(&mut buffer)], &mut meta)
                }) => received,
            };
            let [meta] = meta;
            let Some(connection) = link.connection.borrow().clone().filter(|_| received.is_ok()) else {
                continue;
            };
            let mut packets = buffer[..meta.len].chunks(meta.stride.max(1));
            let empty: &[u8] = &[];
            for payload in std::iter::once(packets.next().unwrap_or(empty)).chain(packets) {
                let Some((flow, packet, new)) = self.number(&meta, live, limits) else {
                    continue;
                };
                if asked != Some(connection.stable_id()) || new && live.fault() == Some(RuleFault::Unknown) {
                    asked = Some(connection.stable_id());
                    tokio::spawn(rules::ask(limits.answer, connection.clone(), live.clone()));
                }
                live.sent(payload.len());
                send(&connection, live.rule.id, flow, packet, payload);
            }
        }
    }

    fn number(&self, meta: &RecvMeta, live: &Arc<Live>, limits: &Limits) -> Option<(u32, u32, bool)> {
        let mut visitors = lock(&self.visitors);
        let Visitors { flows, numbers, next } = &mut *visitors;
        let known = numbers.get(&meta.addr).copied();
        let flow = match known {
            Some(flow) => flow,
            None => {
                if !live.welcomes(meta.addr.ip()) {
                    return None;
                }
                let place = Place::take(live, limits)?;
                let flow = *next;
                *next = next.wrapping_add(1);
                numbers.insert(meta.addr, flow);
                flows.insert(
                    flow,
                    Visitor {
                        address: meta.addr,
                        local: meta.dst_ip,
                        last: Instant::now(),
                        packet: 0,
                        _place: place,
                    },
                );
                flow
            }
        };
        let visitor = flows.get_mut(&flow)?;
        visitor.last = Instant::now();
        visitor.local = meta.dst_ip;
        visitor.packet = visitor.packet.wrapping_add(1);
        Some((flow, visitor.packet, known.is_none()))
    }

    fn reply(&self, packet: &Packet, live: &Live) -> bool {
        let (destination, src_ip) = {
            let mut visitors = lock(&self.visitors);
            let Some(visitor) = visitors.flows.get_mut(&packet.flow) else { return false };
            visitor.last = Instant::now();
            (visitor.address, visitor.local)
        };
        if live.fault() == Some(RuleFault::Unknown) {
            live.set(None);
        }
        let transmit = Transmit {
            destination,
            ecn: None,
            contents: &packet.payload,
            segment_size: None,
            src_ip,
        };
        self.state.try_send((&self.socket).into(), &transmit).is_ok()
    }

    fn sweep(&self, life: Duration) {
        let mut visitors = lock(&self.visitors);
        let Visitors { flows, numbers, .. } = &mut *visitors;
        flows.retain(|_, visitor| {
            let alive = visitor.last.elapsed() < life;
            if !alive {
                numbers.remove(&visitor.address);
            }
            alive
        });
    }
}

pub(crate) struct Flow {
    number: u32,
    socket: UdpSocket,
    last: Mutex<Instant>,
    ended: Notify,
    _place: Place,
}

impl Flow {
    fn begin(shared: &Arc<Shared>, link: &Arc<Link>, live: &Arc<Live>, number: u32, address: Option<IpAddr>, port: u16) -> Option<Arc<Self>> {
        let place = Place::take(live, &shared.limits)?;
        let targets = rules::targets(address);
        let target = targets[live.turn() % targets.len()];
        let socket = match towards(target, port) {
            Ok(socket) => socket,
            Err(_) => {
                live.refused();
                return None;
            }
        };
        let flow = Arc::new(Self {
            number,
            socket,
            last: Mutex::new(Instant::now()),
            ended: Notify::new(),
            _place: place,
        });
        lock(&live.flows).insert(number, flow.clone());
        tokio::spawn(flow.clone().serve(shared.limits.flow, link.clone(), live.clone()));
        Some(flow)
    }

    async fn serve(self: Arc<Self>, life: Duration, link: Arc<Link>, live: Arc<Live>) {
        let answers = async {
            loop {
                consume_budget().await;
                let silent = *lock(&self.last) + life;
                tokio::select! {
                    () = sleep_until(silent) => {
                        if lock(&self.last).elapsed() >= life {
                            break;
                        }
                    }
                    ready = self.socket.readable() => match ready.and_then(|()| self.answer(&link, &live)) {
                        Err(error) if error.kind() != io::ErrorKind::WouldBlock => {
                            self.failed(&error, &live);
                            break;
                        }
                        _ => {}
                    },
                }
            }
        };
        tokio::select! {
            () = live.stop.wait() => {}
            () = self.ended.notified() => {}
            () = answers => {}
        }
        lock(&live.flows).remove(&self.number);
    }

    fn answer(&self, link: &Link, live: &Live) -> io::Result<()> {
        BUFFER.with_borrow_mut(|buffer| {
            let length = self.socket.try_recv(buffer)?;
            *lock(&self.last) = Instant::now();
            live.set(None);
            if let Some(connection) = &*link.connection.borrow() {
                live.sent(length);
                let packet = link.packets.fetch_add(1, Ordering::Relaxed);
                send(connection, live.rule.id, self.number, packet, &buffer[..length]);
            }
            Ok(())
        })
    }

    fn failed(&self, error: &io::Error, live: &Live) {
        if error.kind() == io::ErrorKind::ConnectionRefused {
            live.refused();
            self.ended.notify_one();
        }
    }
}

fn towards(address: IpAddr, port: u16) -> io::Result<UdpSocket> {
    let any: IpAddr = if address.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let socket = std::net::UdpSocket::bind((any, 0))?;
    socket.connect((address, port))?;
    socket.set_nonblocking(true)?;
    tcp::widen(&SockRef::from(&socket))?;
    UdpSocket::from_std(socket)
}

fn allow_fragments(socket: &std::net::UdpSocket) {
    #[cfg(target_os = "linux")]
    let options = [
        (libc::IPPROTO_IP, libc::IP_MTU_DISCOVER, libc::IP_PMTUDISC_WANT),
        (libc::IPPROTO_IPV6, libc::IPV6_MTU_DISCOVER, libc::IPV6_PMTUDISC_WANT),
    ];
    #[cfg(not(target_os = "linux"))]
    let options = [(libc::IPPROTO_IP, libc::IP_DONTFRAG, 0), (libc::IPPROTO_IPV6, libc::IPV6_DONTFRAG, 0)];
    for (level, name, value) in options {
        let size = size_of_val(&value) as libc::socklen_t;
        unsafe { libc::setsockopt(socket.as_raw_fd(), level, name, (&raw const value).cast(), size) };
    }
}
