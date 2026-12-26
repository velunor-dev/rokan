//! UDP rules. Packets may be lost, so `ask` sends until something comes back. The visitor of a packet that is too large
//! comes over IPv6, which allows larger ones than IPv4.

use bytes::Bytes;
use tokio::net::UdpSocket;

use super::*;
use crate::datagram::Parts;

const TCP: Protocol = Protocol::Tcp;
const UDP: Protocol = Protocol::Udp;
const QUIC: [Way; 2] = [WAYS[2], WAYS[3]];

async fn socket(address: &str) -> UdpSocket {
    let socket = std::net::UdpSocket::bind(address).unwrap();
    socket.set_nonblocking(true).unwrap();
    tcp::widen(&socket2::SockRef::from(&socket)).unwrap();
    UdpSocket::from_std(socket).unwrap()
}

async fn echo(address: &str) -> u16 {
    let socket = socket(address).await;
    let port = socket.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buffer = vec![0; 65535];
        while let Ok((length, from)) = socket.recv_from(&mut buffer).await {
            let reply = if length == 0 {
                from.port().to_be_bytes().to_vec()
            } else {
                buffer[..length].to_vec()
            };
            socket.send_to(&reply, from).await.unwrap();
        }
    });
    port
}

async fn visitor(port: u16) -> UdpSocket {
    let socket = socket("127.0.0.1:0").await;
    socket.connect(("127.0.0.1", port)).await.unwrap();
    socket
}

async fn ask(socket: &UdpSocket, said: &[u8]) -> Vec<u8> {
    let mut buffer = vec![0; 65535];
    for _ in 0..40 {
        socket.send(said).await.unwrap();
        if let Ok(length) = tokio::time::timeout(Duration::from_millis(250), socket.recv(&mut buffer)).await {
            buffer.truncate(length.unwrap());
            return buffer;
        }
    }
    panic!("no answer to {} bytes", said.len());
}

async fn silent(socket: &UdpSocket) {
    for _ in 0..3 {
        socket.send(b"hello").await.unwrap();
        let received = tokio::time::timeout(Duration::from_millis(100), socket.recv(&mut [0; 16])).await;
        assert!(received.is_err(), "{received:?}");
    }
}

#[tokio::test]
async fn packets_of_every_size_come_back_whole() {
    for way in QUIC {
        let rule = entry(1, UDP);
        let port = port(&rule);
        let pair = Pair::new(way, quick(), vec![rule], vec![exit(1, UDP, echo("127.0.0.1:0").await)]).await;
        let socket = visitor(port).await;
        for size in [1, 1200, 1500, 9000, 65507] {
            let said: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
            assert!(ask(&socket, &said).await == said, "{way:?} {size}");
        }
        for host in [&pair.entry, &pair.exit] {
            until("every packet is counted", || {
                let status = host.rule(1);
                status.active == 1 && status.sent >= 77208 && status.received >= 77208 && status.fault.is_none()
            })
            .await;
        }
    }
}

#[tokio::test]
async fn visitors_are_apart_and_flows_begin_again() {
    let limits = Limits {
        flow: Duration::from_millis(600),
        connections: 2,
        ..quick()
    };
    let rule = entry(1, UDP);
    let port = port(&rule);
    let pair = Pair::new(QUIC[1], limits, vec![rule], vec![exit(1, UDP, echo("127.0.0.1:0").await)]).await;
    let (one, two) = (visitor(port).await, visitor(port).await);
    let first = ask(&one, b"").await;
    assert_ne!(first, ask(&two, b"").await);
    assert_eq!(ask(&one, b"one").await, b"one");
    assert_eq!(ask(&two, b"two").await, b"two");
    assert_eq!((pair.entry.rule(1).active, pair.exit.rule(1).active), (2, 2));
    let third = visitor(port).await;
    third.send(b"").await.unwrap();
    until("the third is over the limit", || pair.entry.rule(1).refused == 1).await;
    until("silent flows end", || pair.entry.rule(1).active == 0 && pair.exit.rule(1).active == 0).await;
    assert_ne!(first, ask(&one, b"").await);
    ask(&third, b"").await;
}

#[tokio::test]
async fn a_udp_rule_says_what_is_wrong() {
    let closed = own_port();
    let rules: Vec<_> = (1..=3).map(|id| entry(id, UDP)).collect();
    let ports: Vec<_> = rules.iter().map(port).collect();
    let only_six = echo("[::1]:0").await;
    let mut pair = Pair::new(QUIC[0], quick(), rules, vec![exit(2, UDP, closed), exit(3, UDP, only_six)]).await;
    let unknown = visitor(ports[0]).await;
    silent(&unknown).await;
    until("the entry learns that the rule is unknown", || {
        pair.entry.rule(1).fault == Some(RuleFault::Unknown)
    })
    .await;
    silent(&visitor(ports[1]).await).await;
    assert_eq!(pair.exit.rule(2).fault, Some(RuleFault::Target));
    assert_eq!(pair.entry.rule(2).fault, None);
    assert_eq!(ask(&visitor(ports[2]).await, b"IPv6").await, b"IPv6");
    assert_eq!(pair.exit.rule(3).fault, None);
    pair.exit.config.peers[0].rules.push(exit(1, UDP, echo("127.0.0.1:0").await));
    pair.exit.reload().await;
    ask(&unknown, b"known").await;
    assert_eq!(pair.entry.rule(1).fault, None);
}

#[tokio::test]
async fn an_entry_serves_its_source_only() {
    let target = echo("127.0.0.1:0").await;
    let rules = vec![
        from("192.0.2.0/24", entry(1, UDP)),
        from("127.0.0.0/8", entry(2, UDP)),
        from("::1", entry(3, UDP)),
    ];
    let ports: Vec<_> = rules.iter().map(port).collect();
    let mut pair = Pair::new(QUIC[0], quick(), rules, (1..=3).map(|id| exit(id, UDP, target)).collect()).await;
    let stranger = visitor(ports[0]).await;
    silent(&stranger).await;
    assert_eq!((pair.entry.rule(1).active, pair.entry.rule(1).refused, pair.entry.rule(1).sent), (0, 0, 0));
    let four = visitor(ports[1]).await;
    ask(&four, b"IPv4 on a dual-stack socket").await;
    silent(&visitor(ports[2]).await).await;
    let six = socket("[::1]:0").await;
    six.connect(("::1", ports[2])).await.unwrap();
    ask(&six, b"IPv6").await;

    let rules = &mut pair.entry.config.peers[0].rules;
    rules[0] = from("127.0.0.1", rules[0].clone());
    rules[1] = from("192.0.2.1", rules[1].clone());
    pair.entry.reload().await;
    assert_eq!(pair.entry.rule(2).active, 1);
    ask(&four, b"the flow goes on").await;
    silent(&visitor(ports[1]).await).await;
    ask(&stranger, b"now welcome").await;
}

#[tokio::test]
async fn a_packet_that_is_too_large_is_dropped_whole() {
    let target = socket("[::1]:0").await;
    let rule = entry(1, UDP);
    let entry = port(&rule);
    let exits = vec![exit(1, UDP, target.local_addr().unwrap().port())];
    let _pair = Pair::new(QUIC[0], quick(), vec![rule], exits).await;
    let visitor = socket("[::1]:0").await;
    visitor.connect(("::1", entry)).await.unwrap();
    let mut buffer = vec![0; 65535];
    let flow = soon(async {
        loop {
            visitor.send(b"small").await.unwrap();
            if let Ok(received) = tokio::time::timeout(Duration::from_millis(250), target.recv_from(&mut buffer)).await {
                break received.unwrap().1;
            }
        }
    })
    .await;
    while target.try_recv(&mut buffer).is_ok() {}
    let large = vec![1; 65520];
    for _ in 0..3 {
        visitor.send(&large).await.unwrap();
        target.send_to(&large, flow).await.unwrap();
    }
    for socket in [&target, &visitor] {
        let received = tokio::time::timeout(Duration::from_millis(300), socket.recv(&mut buffer)).await;
        assert!(received.is_err(), "{received:?}");
    }
}

#[tokio::test]
async fn a_rule_serves_its_own_protocol_only() {
    for way in QUIC {
        let reached = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let noted = reached.clone();
        let target = service(move |_| {
            noted.store(true, std::sync::atomic::Ordering::Relaxed);
            async {}
        })
        .await;
        let packets = socket(&format!("127.0.0.1:{target}")).await;
        let rules = vec![entry(1, UDP), entry(2, TCP)];
        let ports = [port(&rules[0]), port(&rules[1])];
        let pair = Pair::new(way, quick(), rules, vec![exit(1, TCP, target), exit(2, UDP, target)]).await;
        silent(&visitor(ports[0]).await).await;
        turned_away(ports[1]).await;
        for id in [1, 2] {
            until("the entry learns that there is no such rule", || {
                pair.entry.rule(id).fault == Some(RuleFault::Unknown)
            })
            .await;
            let status = pair.exit.rule(id);
            assert_eq!((status.active, status.received), (0, 0));
        }
        assert!(packets.try_recv(&mut [0; 16]).is_err());
        assert!(!reached.load(std::sync::atomic::Ordering::Relaxed));
    }
}

#[tokio::test]
async fn a_new_flow_does_not_complete_the_answers_of_the_old_one() {
    let limits = Limits {
        flow: Duration::from_millis(300),
        ..quick()
    };
    let target = socket("127.0.0.1:0").await;
    let mut listens = Host::new(limits.clone());
    let mut dials = Host::new(limits);
    let exits = vec![exit(1, UDP, target.local_addr().unwrap().port())];
    introduce(&mut dials, &mut listens, Transport::Quic, [vec![], exits]);
    listens.start().await;
    let identity = Identity::new(&std::fs::read(dials.dir.path().join("key")).unwrap()).unwrap();
    let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(identity.client(&listens.key)).unwrap();
    let config = quinn::ClientConfig::new(Arc::new(crypto));
    let endpoint = quinn::Endpoint::client((IpAddr::from([127, 0, 0, 1]), 0).into()).unwrap();
    let connecting = endpoint.connect_with(config, listens.address().parse().unwrap(), "peer").unwrap();
    let connection = connecting.await.unwrap();
    until("the link is up", || listens.peer(&dials.key).link == LinkState::Up).await;

    let mut parts = Parts::new(&Limits::default());
    let mut whole = None;
    for (content, lost) in [(1, true), (2, false)] {
        connection.send_datagram(part(1, 0, 1, b"question")).unwrap();
        let (_, flow) = soon(target.recv_from(&mut [0; 16])).await.unwrap();
        target.send_to(&[content; 3000], flow).await.unwrap();
        for index in 0..3 {
            let datagram = soon(connection.read_datagram()).await.unwrap();
            if index == 0 || !lost {
                whole = parts.take(datagram).or(whole);
            }
        }
        until("the flow ends", || listens.rule(1).active == 0).await;
    }
    assert!(whole.unwrap().payload[..] == [2; 3000]);
}

fn part(packet: u32, part: u8, parts: u8, payload: &[u8]) -> Bytes {
    let mut datagram = vec![0, 0, 0, 1, 0, 0, 0, 2];
    datagram.extend(packet.to_be_bytes());
    datagram.extend([part, parts]);
    datagram.extend(payload);
    datagram.into()
}

#[tokio::test(start_paused = true)]
async fn a_lost_part_costs_its_packet_only() {
    let limits = Limits::default();
    let mut parts = Parts::new(&limits);
    let mut take = |packet, index, count, payload: &[u8]| parts.take(part(packet, index, count, payload)).map(|packet| packet.payload.to_vec());
    assert_eq!(take(0, 0, 1, b"whole"), Some(b"whole".to_vec()));
    assert_eq!(take(1, 0, 1, b""), Some(vec![]));
    for (index, count) in [(0, 0), (3, 3), (255, 1)] {
        assert_eq!(take(2, index, count, b"impossible"), None);
    }
    assert_eq!(take(3, 1, 2, b"b"), None);
    assert_eq!(take(4, 2, 3, b"c"), None);
    assert_eq!(take(4, 0, 3, b"a"), None);
    assert_eq!(take(4, 0, 3, b"again"), None);
    assert_eq!(take(4, 1, 3, b"b"), Some(b"abc".to_vec()));
    sleep(Duration::from_secs(6)).await;
    assert_eq!(take(3, 0, 2, b"too late"), None);
    assert_eq!(take(5, 0, 2, b"a"), None);
    for packet in 0..256 {
        assert_eq!(take(6 + packet, 0, 2, b"a"), None);
    }
    assert_eq!(take(5, 1, 2, b"the oldest was given up"), None);
    assert_eq!(take(261, 1, 2, b"b"), Some(b"ab".to_vec()));
    assert_eq!(take(260 + (1 << 16), 1, 2, b"of a much later packet"), None);
    let largest = [0; 40000];
    assert_eq!((take(2001, 0, 2, &largest), take(2001, 1, 2, &largest)), (None, None));
    assert_eq!(take(2002, 0, 3, &largest), None);
    assert_eq!((take(2002, 1, 3, b""), take(2002, 2, 3, b"")), (None, None));
    drop(take);
    let received = Bytes::from([part(3000, 0, 2, b"a"), vec![0; 60000].into()].concat());
    assert!(parts.take(received.slice(..15)).is_none());
    assert!(received.is_unique(), "a waiting part holds all that arrived with it");
    assert!(parts.take(Bytes::from_static(b"short")).is_none());
}
