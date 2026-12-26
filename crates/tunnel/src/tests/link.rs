//! Links and the visitors on them. `raw` sends frames that our own dialer never sends. A visitor that has sent its end
//! leaves QUIC nothing to report on that half of its stream, so a break has to show on the connection.

use tokio::io::AsyncRead;
use tokio_rustls::TlsConnector;

use super::*;

const TCP: Protocol = Protocol::Tcp;

async fn raw(from: &Host, to: &Host) -> tokio_rustls::client::TlsStream<TcpStream> {
    let identity = Identity::new(&std::fs::read(from.dir.path().join("key")).unwrap()).unwrap();
    let socket = TcpStream::connect(to.address()).await.unwrap();
    let name = IpAddr::from([127, 0, 0, 1]).into();
    TlsConnector::from(Arc::new(identity.client(&to.key))).connect(name, socket).await.unwrap()
}

fn slow_places(host: &Host) -> usize {
    let shared = &host.running.as_ref().unwrap().1.shared;
    lock(&shared.links).values().next().unwrap().slow_places()
}

async fn ended(stream: &mut (impl AsyncRead + Unpin)) {
    let read = soon(stream.read(&mut [0; 1])).await;
    assert!(!matches!(read, Ok(1..)), "{read:?}");
}

#[tokio::test]
async fn carries_both_ways_and_counts_exactly() {
    for way in WAYS {
        let (pair, port) = Pair::one(way, quick(), echo().await).await;
        let data: Vec<u8> = (0..3_000_001_u32).map(|n| (n % 251) as u8).collect();
        let (mut reader, mut writer) = visit(port).await.into_split();
        let sent = data.clone();
        let sending = tokio::spawn(async move {
            writer.write_all(&sent).await.unwrap();
            writer.shutdown().await.unwrap();
        });
        let mut back = Vec::new();
        soon(reader.read_to_end(&mut back)).await.unwrap();
        sending.await.unwrap();
        assert!(back == data, "{way:?}");
        until("the places are free", || pair.entry.rule(1).active == 0 && pair.exit.rule(1).active == 0).await;
        for host in [&pair.entry, &pair.exit] {
            let expected = RuleStatus {
                id: 1,
                active: 0,
                refused: 0,
                received: data.len() as u64,
                sent: data.len() as u64,
                fault: None,
            };
            assert_eq!(host.rule(1), expected, "{way:?}");
            let status = host.status();
            assert!(status.peers[0].handshake.unwrap() >= status.since);
            until("the round trip is measured", || host.status().peers[0].rtt.is_some()).await;
        }
    }
}

#[tokio::test]
async fn a_half_closed_connection_stays_half_closed() {
    for way in WAYS {
        let after = service(|mut stream| async move {
            let mut said = Vec::new();
            stream.read_to_end(&mut said).await.unwrap();
            stream.write_all(&said).await.unwrap();
        })
        .await;
        let first = service(|mut stream| async move {
            stream.write_all(b"greeting").await.unwrap();
            stream.shutdown().await.unwrap();
            let mut said = Vec::new();
            stream.read_to_end(&mut said).await.unwrap();
            assert_eq!(said, b"late");
        })
        .await;
        let rules = vec![entry(1, TCP), entry(2, TCP)];
        let ports = [port(&rules[0]), port(&rules[1])];
        let pair = Pair::new(way, quick(), rules, vec![exit(1, TCP, after), exit(2, TCP, first)]).await;
        let mut back = Vec::new();
        let mut visitor = visit(ports[0]).await;
        visitor.write_all(b"question").await.unwrap();
        visitor.shutdown().await.unwrap();
        soon(visitor.read_to_end(&mut back)).await.unwrap();
        assert_eq!(back, b"question");
        let mut visitor = visit(ports[1]).await;
        back.clear();
        soon(visitor.read_to_end(&mut back)).await.unwrap();
        assert_eq!(back, b"greeting");
        visitor.write_all(b"late").await.unwrap();
        visitor.shutdown().await.unwrap();
        until("the late words arrive", || pair.exit.rule(2).received == 4 && pair.exit.rule(2).active == 0).await;
    }
}

#[tokio::test]
async fn a_broken_transfer_does_not_look_complete() {
    for way in WAYS {
        let target = service(|mut stream| async move {
            stream.write_all(b"half").await.unwrap();
            stream.read_u8().await.unwrap();
            stream.set_zero_linger().unwrap();
        })
        .await;
        let (_pair, port) = Pair::one(way, quick(), target).await;
        let mut visitor = visit(port).await;
        let mut half = [0; 4];
        soon(visitor.read_exact(&mut half)).await.unwrap();
        visitor.write_all(b"x").await.unwrap();
        assert!(soon(visitor.read(&mut half)).await.is_err(), "{way:?}");
    }
}

#[tokio::test]
async fn a_stranger_is_refused_on_either_side() {
    for transport in [Transport::Tcp, Transport::Quic] {
        let mut listens = Host::new(quick());
        let mut stranger = Host::new(quick());
        introduce(&mut stranger, &mut listens, transport, [vec![entry(1, TCP)], vec![]]);
        listens.config.peers[0].key = generate().1;
        let begun = now();
        listens.start().await;
        stranger.start().await;
        until("the stranger is refused", || stranger.peer(&listens.key).link == LinkState::Refused).await;
        assert_eq!(listens.status().peers[0].link, LinkState::Connecting);
        let down = stranger.peer(&listens.key).down;
        assert!(down.is_some_and(|down| (begun..=now()).contains(&down)), "{down:?}");
        sleep(Duration::from_millis(1100)).await;
        assert_eq!(stranger.peer(&listens.key).down, down);
        assert!(listens.status().peers[0].down.is_some());

        let mut deceived = Host::new(quick());
        introduce(&mut deceived, &mut listens, transport, [vec![], vec![]]);
        let other = generate().1;
        deceived.config.peers[0].key = other.clone();
        listens.reload().await;
        deceived.start().await;
        until("the wrong server is refused", || deceived.peer(&other).link == LinkState::Refused).await;
        assert_eq!(listens.peer(&deceived.key).link, LinkState::Connecting);
    }
}

#[tokio::test]
async fn a_peer_reaches_only_its_own_rules() {
    for way in WAYS {
        let target = echo().await;
        let rules = vec![entry(1, TCP), entry(2, TCP), entry(3, TCP)];
        let ports: Vec<_> = rules.iter().map(port).collect();
        let closed = own_port();
        let mut pair = Pair::new(way, quick(), rules, vec![exit(1, TCP, target), exit(3, TCP, closed)]).await;
        let mut other = Host::new(quick());
        introduce(&mut other, &mut pair.exit, way.transport, [vec![], vec![exit(2, TCP, target)]]);
        pair.exit.reload().await;
        turned_away(ports[1]).await;
        assert_eq!(pair.entry.rule(2).fault, Some(RuleFault::Unknown));
        assert_eq!(pair.exit.rule(2).active, 0);
        turned_away(ports[2]).await;
        assert_eq!(
            (pair.entry.rule(3).fault, pair.exit.rule(3).fault),
            (Some(RuleFault::Target), Some(RuleFault::Target))
        );
        heard(&mut visit(ports[0]).await, b"still here").await;
        assert_eq!(
            (pair.entry.peer(&pair.exit.key).link, pair.entry.peer(&pair.exit.key).down),
            (LinkState::Up, None)
        );
        pair.exit.config.peers[0].rules.push(exit(2, TCP, target));
        pair.exit.config.peers.truncate(1);
        pair.exit.reload().await;
        heard(&mut visit(ports[1]).await, b"now known").await;
        assert_eq!(pair.entry.rule(2).fault, None);
    }
}

#[tokio::test]
async fn a_port_in_use_concerns_one_rule_and_recovers() {
    let used = tcp::listener(own_port()).unwrap();
    let taken = used.local_addr().unwrap().port();
    let target = echo().await;
    let side = Side::Entry { port: taken, source: None };
    let rules = vec![Rule { id: 1, protocol: TCP, side }, entry(2, TCP)];
    let free = port(&rules[1]);
    let pair = Pair::new(WAYS[0], quick(), rules, vec![exit(1, TCP, target), exit(2, TCP, target)]).await;
    assert_eq!(pair.entry.rule(1).fault, Some(RuleFault::PortInUse));
    heard(&mut visit(free).await, b"other rule").await;
    drop(used);
    until("the port is taken over", || pair.entry.rule(1).fault.is_none()).await;
    heard(&mut visit(taken).await, b"recovered").await;
}

#[tokio::test]
async fn the_tunnel_port_in_use_is_reported_and_recovers() {
    let used = tcp::listener(own_port()).unwrap();
    let mut listens = Host::new(quick());
    let mut dials = Host::new(quick());
    listens.config.listen = Some(used.local_addr().unwrap().port());
    introduce(&mut dials, &mut listens, Transport::Tcp, [vec![], vec![]]);
    listens.start().await;
    let fault = ListenFaults {
        tcp: Some(ListenFault::PortInUse),
        quic: None,
    };
    assert_eq!(listens.status().listen, fault);
    drop(used);
    until("the port is taken over", || listens.status().listen.tcp.is_none()).await;
    dials.start().await;
    until("the link is up", || dials.peer(&listens.key).link == LinkState::Up).await;
}

#[tokio::test]
async fn connections_above_the_limit_are_closed_and_counted() {
    for way in WAYS {
        let limits = |connections| Limits { connections, ..quick() };
        let (mut pair, port) = Pair::one(way, limits(6), echo().await).await;
        let mut held = Vec::new();
        for _ in 0..6 {
            let mut visitor = visit(port).await;
            heard(&mut visitor, b"in").await;
            held.push(visitor);
        }
        turned_away(port).await;
        assert_eq!((pair.entry.rule(1).active, pair.entry.rule(1).refused, pair.exit.rule(1).refused), (6, 1, 0));
        for visitor in &mut held {
            heard(visitor, b"unharmed").await;
        }
        held.clear();
        until("the places are free", || pair.entry.rule(1).active == 0).await;
        heard(&mut visit(port).await, b"room again").await;

        pair.exit.kill();
        pair.exit.limits = limits(1);
        pair.exit.start().await;
        until("the entry sees the restart", || pair.exit.peer(&pair.entry.key).link == LinkState::Up).await;
        let mut only = visit(port).await;
        heard(&mut only, b"in").await;
        turned_away(port).await;
        assert_eq!((pair.entry.rule(1).refused, pair.exit.rule(1).refused), (2, 1));
        heard(&mut only, b"unharmed").await;
    }
}

#[tokio::test]
async fn silent_connections_are_closed_and_limited() {
    let limits = Limits {
        handshake: Duration::from_millis(1500),
        first: Duration::from_millis(1500),
        pending_source: 3,
        ..quick()
    };
    let mut host = Host::new(limits);
    let mut known = Host::new(quick());
    introduce(&mut known, &mut host, Transport::Tcp, [vec![], vec![]]);
    host.start().await;
    let mut silent = TcpStream::connect(host.address()).await.unwrap();
    let mut mute = raw(&known, &host).await;
    let mut halting = raw(&known, &host).await;
    halting.write_all(&[tcp::OPEN, 0, 0]).await.unwrap();
    let begun = Instant::now();
    let mut over = TcpStream::connect(host.address()).await.unwrap();
    ended(&mut over).await;
    assert!(begun.elapsed() < Duration::from_millis(500));
    assert_eq!(host.status().refused, 1);
    ended(&mut silent).await;
    ended(&mut mute).await;
    ended(&mut halting).await;
    let mut unknown = raw(&known, &host).await;
    unknown.write_all(&[9]).await.unwrap();
    ended(&mut unknown).await;
}

#[test]
fn sources_are_addresses_or_ipv6_networks() {
    let gate = Arc::new(Gate::default());
    let limits = Limits {
        pending: 4,
        pending_source: 2,
        ..Limits::default()
    };
    let enter = |address: &str| gate.enter(address.parse().unwrap(), &limits);
    let first = enter("192.0.2.1").unwrap();
    let _mapped = enter("::ffff:192.0.2.1").unwrap();
    assert!(enter("192.0.2.1").is_none());
    let _six = [enter("2001:db8:0:1::1").unwrap(), enter("2001:db8:0:1:ffff::2").unwrap()];
    assert!(enter("2001:db8:0:1::3").is_none());
    assert!(enter("192.0.2.2").is_none());
    drop(first);
    assert!(enter("192.0.2.2").is_some());
}

#[tokio::test]
async fn a_visitor_that_stops_reading_slows_nobody() {
    for way in WAYS {
        let target = service(|mut stream| async move { while stream.write_all(&[7; 64 << 10]).await.is_ok() {} }).await;
        let (pair, port) = Pair::one(way, quick(), target).await;
        let mut stopped = visit(port).await;
        stopped.read_exact(&mut [0; 1]).await.unwrap();
        let mut fast = visit(port).await;
        let mut left = 100 << 20;
        let mut chunk = vec![0; 1 << 20];
        while left > 0 {
            left -= soon(fast.read(&mut chunk)).await.unwrap().min(left);
        }
        drop(fast);
        until("the fast one is gone", || pair.exit.rule(1).active == 1).await;
        let deadline = Instant::now() + PATIENCE;
        let mut held = 0;
        while held != pair.exit.rule(1).sent {
            assert!(Instant::now() < deadline, "{way:?}: the exit still reads for a visitor that does not");
            held = pair.exit.rule(1).sent;
            sleep(Duration::from_millis(300)).await;
        }
    }
}

#[tokio::test]
async fn a_burst_of_visitors_completes() {
    for way in WAYS {
        let (pair, port) = Pair::one(way, quick(), echo().await).await;
        let visitors: Vec<_> = (0..100_u32)
            .map(|n| {
                tokio::spawn(async move {
                    let mut visitor = visit(port).await;
                    heard(&mut visitor, &n.to_be_bytes()).await;
                    visitor
                })
            })
            .collect();
        let mut held = Vec::new();
        for visitor in visitors {
            held.push(visitor.await.unwrap());
        }
        assert_eq!((pair.entry.rule(1).active, pair.exit.rule(1).active), (100, 100));
        let refused = pair.entry.status().refused + pair.exit.status().refused;
        assert!(refused < 10, "{way:?}: {refused}, although a dialer has few handshakes at once");
    }
}

#[tokio::test]
async fn spares_grow_with_use_and_shrink_when_idle() {
    let limits = Limits {
        spare_life: Duration::from_millis(400),
        ..quick()
    };
    let (pair, port) = Pair::one(WAYS[1], limits.clone(), echo().await).await;
    let spares = || {
        let shared = &pair.entry.running.as_ref().unwrap().1.shared;
        2 * limits.spare_most - lock(&shared.links).values().next().unwrap().spares.available_permits()
    };
    until("the first spares wait", || spares() == 4).await;
    let mut held = Vec::new();
    for _ in 0..3 {
        let mut visitor = visit(port).await;
        heard(&mut visitor, b"in").await;
        held.push(visitor);
    }
    until("each used one is replaced by two", || spares() == 7).await;
    until("the surplus is let go", || spares() == 4).await;
    for visitor in &mut held {
        heard(visitor, b"unharmed").await;
    }
}

#[tokio::test]
async fn a_reload_touches_only_what_changed() {
    for way in WAYS {
        let target = echo().await;
        let rules = vec![entry(1, TCP), entry(2, TCP)];
        let ports = [port(&rules[0]), port(&rules[1])];
        let limits = Limits {
            wait: Duration::from_millis(500),
            ..quick()
        };
        let mut pair = Pair::new(way, limits, rules, vec![exit(1, TCP, target), exit(2, TCP, target)]).await;
        let mut third = Host::new(quick());
        let own = entry(1, TCP);
        let its = port(&own);
        introduce(&mut third, &mut pair.exit, way.transport, [vec![own], vec![exit(1, TCP, target)]]);
        pair.exit.reload().await;
        third.start().await;
        let mut visitors = [visit(ports[0]).await, visit(ports[1]).await, visit(its).await];
        for visitor in &mut visitors {
            heard(visitor, b"in").await;
        }

        pair.entry.config.peers[0].rules.remove(1);
        let moved = Side::Entry { port: ports[1], source: None };
        pair.entry.config.peers[0].rules.push(Rule {
            id: 5,
            protocol: TCP,
            side: moved,
        });
        pair.entry.reload().await;
        ended(&mut visitors[1]).await;
        assert_eq!(pair.entry.rule(5).fault, None);
        heard(&mut visitors[0], b"unharmed").await;
        heard(&mut visitors[2], b"unharmed").await;

        let key = pair.entry.key.clone();
        pair.exit.config.peers.retain(|peer| peer.key != key);
        pair.exit.reload().await;
        ended(&mut visitors[0]).await;
        until("the removed peer is out", || pair.entry.peer(&pair.exit.key).link != LinkState::Up).await;
        turned_away(ports[0]).await;
        if way.entry_dials {
            until("the removed peer is refused", || pair.entry.peer(&pair.exit.key).link == LinkState::Refused).await;
        }
        heard(&mut visitors[2], b"unharmed").await;
    }
}

#[tokio::test]
async fn a_link_recovers_when_the_other_side_comes_back() {
    for way in WAYS {
        for clean in [true, false] {
            let limits = Limits {
                wait: Duration::from_millis(300),
                silence: Duration::from_secs(2),
                keepalive: Duration::from_millis(500),
                ..quick()
            };
            let (mut pair, port) = Pair::one(way, limits, echo().await).await;
            let mut visitor = visit(port).await;
            heard(&mut visitor, b"in").await;
            let lost = now();
            if clean {
                pair.exit.stop().await;
            } else {
                pair.exit.kill();
            }
            ended(&mut visitor).await;
            turned_away(port).await;
            until("the loss is noticed", || pair.entry.peer(&pair.exit.key).link == LinkState::Unreachable).await;
            assert!(pair.entry.peer(&pair.exit.key).down.is_some_and(|down| (lost..=now()).contains(&down)));
            pair.exit.start().await;
            pair.up().await;
            assert_eq!(pair.entry.peer(&pair.exit.key).down, None);
            heard(&mut visit(port).await, b"back").await;
        }
    }
}

#[tokio::test]
async fn a_restarted_quic_peer_says_that_the_old_connection_is_gone() {
    let limits = Limits {
        keepalive: Duration::from_millis(200),
        ..quick()
    };
    let (mut pair, port) = Pair::one(WAYS[2], limits, echo().await).await;
    pair.exit.kill();
    pair.exit.start().await;
    pair.up().await;
    heard(&mut visit(port).await, b"back").await;
}

#[tokio::test]
async fn an_entry_serves_its_source_only() {
    let target = echo().await;
    let rules = vec![
        from("192.0.2.0/24", entry(1, TCP)),
        from("127.0.0.0/8", entry(2, TCP)),
        from("::/64", entry(3, TCP)),
    ];
    let ports: Vec<_> = rules.iter().map(port).collect();
    let exits = (1..=3).map(|id| exit(id, TCP, target)).collect();
    let mut pair = Pair::new(WAYS[0], quick(), rules, exits).await;
    turned_away(ports[0]).await;
    let mut four = visit(ports[1]).await;
    heard(&mut four, b"IPv4 on a dual-stack listener").await;
    turned_away(ports[2]).await;
    let mut six = TcpStream::connect(("::1", ports[2])).await.unwrap();
    heard(&mut six, b"IPv6").await;
    assert_eq!((pair.entry.rule(1).refused, pair.entry.rule(1).active, pair.entry.rule(1).sent), (0, 0, 0));
    assert_eq!(pair.entry.rule(1).fault, None);

    let rules = &mut pair.entry.config.peers[0].rules;
    rules[0] = from("127.0.0.1", rules[0].clone());
    rules[1] = from("192.0.2.1", rules[1].clone());
    pair.entry.reload().await;
    heard(&mut four, b"still connected").await;
    turned_away(ports[1]).await;
    heard(&mut visit(ports[0]).await, b"now welcome").await;
}

#[tokio::test(start_paused = true)]
async fn a_silent_control_connection_ends() {
    let limits = Limits::default();
    let (ours, mut theirs) = tokio::io::duplex(64);
    let begun = Instant::now();
    let answered = tokio::spawn(async move {
        for _ in 0..3 {
            assert_eq!(theirs.read_u8().await.unwrap(), 0);
            sleep(Duration::from_millis(30)).await;
            theirs.write_u8(1).await.unwrap();
        }
        theirs
    });
    let mut trips = Vec::new();
    let error = tcp::control(&limits, ours, |rtt| trips.push(rtt)).await;
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(trips, [Duration::from_millis(30); 3]);
    let spent = begun.elapsed();
    assert!((Duration::from_secs(85)..Duration::from_secs(86)).contains(&spent), "{spent:?}");
    drop(answered.await.unwrap());
}

#[test]
fn pauses_double_up_to_a_limit() {
    let mut retry = Retry::new(&Limits::default());
    for seconds in [1, 2, 4, 8, 16, 30, 30] {
        let pause = retry.pause().as_secs_f64();
        assert!((seconds as f64..=seconds as f64 * 1.125).contains(&pause), "{pause}");
    }
    retry.reset();
    assert!(retry.pause() < Duration::from_secs(2));
}

#[test]
fn configurations_that_cannot_work_are_refused() {
    let peer = |dial: Option<&str>, transport, rules| Peer {
        key: generate().1,
        dial: dial.map(Into::into),
        transport,
        rules,
    };
    let here = Some("198.51.100.1:443");
    let twice = peer(here, Transport::Tcp, vec![]);
    let zero = Rule {
        id: 1,
        protocol: TCP,
        side: Side::Entry { port: 0, source: None },
    };
    for (listen, peers) in [
        (Some(0), vec![]),
        (None, vec![peer(None, Transport::Tcp, vec![])]),
        (None, vec![twice.clone(), twice]),
        (None, vec![peer(here, Transport::Tcp, vec![exit(1, TCP, 1), exit(1, TCP, 2)])]),
        (None, vec![peer(here, Transport::Tcp, vec![exit(1, Protocol::Udp, 1)])]),
        (None, vec![peer(here, Transport::Tcp, vec![zero])]),
        (None, vec![peer(here, Transport::Tcp, vec![exit(1, TCP, 0)])]),
        (None, vec![peer(Some("198.51.100.1"), Transport::Tcp, vec![])]),
    ] {
        let config = Config { listen, peers };
        assert!(config::check(&config).is_err(), "{config:?}");
    }
    for (dial, parts) in [
        ("a.example:80", Some(("a.example", 80))),
        ("[2001:db8::1]:443", Some(("2001:db8::1", 443))),
        ("2001:db8::1:443", None),
        ("[a.example]:80", None),
        ("a.example:0", None),
        (":80", None),
        ("a b:80", None),
        ("a.example", None),
    ] {
        if let Some((host, _)) = parts {
            assert!(is_host(host), "{host}");
        }
        assert_eq!(config::split(dial), parts, "{dial}");
    }
    let source = |text: &str| format!(r#"{{"id":1,"protocol":"tcp","side":{{"entry":{{"port":1,"source":"{text}"}}}}}}"#);
    assert_eq!(
        serde_json::from_str::<Rule>(&source("192.0.2.9/24")).unwrap(),
        from(
            "192.0.2.0/24",
            Rule {
                id: 1,
                protocol: TCP,
                side: Side::Entry { port: 1, source: None }
            }
        )
    );
    assert!(serde_json::from_str::<Rule>(&source("192.0.2.0/33")).is_err());
    let unknown = r#"{"listen":null,"peers":[],"extra":1}"#;
    assert!(serde_json::from_str::<Config>(unknown).is_err());
}

#[tokio::test]
async fn the_control_socket_answers_and_a_bad_reload_changes_nothing() {
    let target = echo().await;
    let (pair, port) = Pair::one(WAYS[0], quick(), target).await;
    let socket = pair.entry.dir.path().join("control.sock");
    let path = socket.clone();
    let (runtime, node) = pair.entry.running.as_ref().unwrap();
    let node = node.clone();
    runtime.spawn(async move { control::serve(&node, &path).await });
    until("the socket is there", || socket.exists()).await;
    let ask = async |request: &'static str| {
        let socket = socket.clone();
        let answer = tokio::task::spawn_blocking(move || ask::<Status>(&socket, request, Duration::from_secs(10)));
        answer.await.unwrap().map_err(|error| (error.kind(), error.to_string()))
    };
    let refused = |answer: Result<Status, (io::ErrorKind, String)>, reason: &str| {
        let (kind, message) = answer.unwrap_err();
        assert!(kind == io::ErrorKind::Other && message.starts_with(reason), "{kind} {message}");
    };
    let mut visitor = visit(port).await;
    heard(&mut visitor, b"in").await;
    let status = ask("status").await.unwrap();
    assert_eq!((status.version.as_str(), status.peers[0].rules[0].active), (rokan_collect::AGENT_VERSION, 1));
    assert_eq!(ask("reload").await.unwrap().peers.len(), 1);
    std::fs::write(pair.entry.dir.path().join("config.json"), r#"{"listen":null}"#).unwrap();
    refused(ask("reload").await, "missing field");
    refused(ask("remove").await, "unknown request");
    pair.entry.write();
    std::fs::write(pair.entry.dir.path().join("key"), generate().0).unwrap();
    refused(ask("reload").await, "the key has changed");
    heard(&mut visitor, b"unharmed").await;
    use std::os::unix::fs::MetadataExt;
    assert_eq!(socket.metadata().unwrap().mode() & 0o777, 0o600);
}

#[test]
fn the_agent_takes_only_a_short_answer_in_time() {
    use std::io::{Read, Write};
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("control.sock");
    let asked = |limit| ask::<Status>(&socket, "status", Duration::from_millis(limit)).unwrap_err().kind();
    assert_eq!(asked(100), io::ErrorKind::NotFound);
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let silent = asked(100);
    assert!(matches!(silent, io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut), "{silent}");
    listener.accept().unwrap();
    for (piece, pause, limit, expected) in [
        ("{}", 0, 10000, io::ErrorKind::InvalidData),
        ("not JSON", 0, 10000, io::ErrorKind::InvalidData),
        ("[", 0, 10000, io::ErrorKind::FileTooLarge),
        (" ", 20, 300, io::ErrorKind::TimedOut),
    ] {
        let times = if piece == "[" { 2 << 20 } else { 1 };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let (mut stream, _) = listener.accept().unwrap();
                stream.read_exact(&mut [0; 7]).unwrap();
                let whole = piece.repeat(times);
                if pause == 0 {
                    return drop(stream.write_all(whole.as_bytes()));
                }
                while stream.write_all(piece.as_bytes()).is_ok() {
                    std::thread::sleep(Duration::from_millis(pause));
                }
            });
            let error = asked(limit);
            assert!(error == expected || pause > 0 && error == io::ErrorKind::WouldBlock, "{piece} {error}");
        });
    }
}

#[test]
fn the_limits_are_those_of_the_design() {
    let Limits {
        connections,
        pending,
        pending_source,
        slow_most,
        partial,
        ..
    } = Limits::default();
    assert_eq!((connections, pending, pending_source, slow_most, partial), (1024, 256, 16, 32, 256));
    let limits = Limits::default();
    let seconds = [
        limits.handshake,
        limits.first,
        limits.wait,
        limits.answer,
        limits.target,
        limits.silence,
        limits.flow,
        limits.slow,
    ];
    assert_eq!(seconds.map(|time| time.as_secs()), [10, 10, 10, 10, 4, 45, 60, 10]);
}

#[tokio::test]
async fn slow_connections_do_not_stop_the_others() {
    let limits = Limits {
        slow: Duration::from_secs(1),
        ..quick()
    };
    for (way, reads) in [(WAYS[2], false), (WAYS[3], true)] {
        let target = service(|mut stream| async move {
            match stream.read_u8().await.unwrap() {
                b'n' => std::future::pending().await,
                b'a' => drop(tokio::io::copy(&mut stream, &mut tokio::io::sink()).await),
                _ => while stream.write_all(&[7; 64 << 10]).await.is_ok() {},
            }
        })
        .await;
        let (pair, port) = Pair::one(way, limits.clone(), target).await;
        let mut stopped = Vec::new();
        for _ in 0..40 {
            let mut visitor = visit(port).await;
            if reads {
                visitor.write_all(b"n").await.unwrap();
                stopped.push(tokio::spawn(async move { while visitor.write_all(&[7; 64 << 10]).await.is_ok() {} }));
            } else {
                visitor.write_all(b"w").await.unwrap();
                visitor.read_exact(&mut [0; 1]).await.unwrap();
                stopped.push(tokio::spawn(async move {
                    let _held = visitor;
                    std::future::pending().await
                }));
            }
        }
        until("the slow ones above the limit are gone", || {
            pair.entry.rule(1).active == 32 && pair.exit.rule(1).active == 32
        })
        .await;
        let mut normal = visit(port).await;
        let mut chunk = vec![0; 1 << 20];
        normal.write_all(if reads { b"a" } else { b"w" }).await.unwrap();
        for _ in 0..50 {
            if reads {
                soon(normal.write_all(&chunk)).await.unwrap();
            } else {
                soon(normal.read_exact(&mut chunk)).await.unwrap();
            }
        }
        assert_eq!(
            (pair.entry.rule(1).active, slow_places(if reads { &pair.exit } else { &pair.entry })),
            (33, 0),
            "{way:?}"
        );
        if !reads {
            stopped.iter().for_each(tokio::task::JoinHandle::abort);
            until("the places are free", || pair.entry.rule(1).active == 1 && slow_places(&pair.entry) == 32).await;
        }
    }
}

#[tokio::test]
async fn a_paused_visitor_goes_on() {
    let limits = Limits {
        slow: Duration::from_millis(300),
        slow_most: 1,
        ..quick()
    };
    for way in WAYS {
        let target = service(|mut stream| async move {
            stream.write_all(&vec![7; (20 << 20) + 1]).await.unwrap();
            let _ = stream.read_u8().await;
        })
        .await;
        let (pair, port) = Pair::one(way, limits.clone(), target).await;
        let places = if way.transport == Transport::Quic { 0 } else { 1 };
        let mut held = Vec::new();
        for _ in 0..2 {
            let mut paused = visit(port).await;
            paused.read_exact(&mut [0; 1]).await.unwrap();
            until("it counts as slow", || slow_places(&pair.entry) == places).await;
            sleep(limits.slow * 4).await;
            soon(paused.read_exact(&mut vec![0; 20 << 20])).await.unwrap();
            until("the place is free", || slow_places(&pair.entry) == 1).await;
            held.push(paused);
        }
    }
}

#[tokio::test]
async fn silence_does_not_count_as_a_pause() {
    let limits = Limits {
        slow: Duration::from_secs(1),
        slow_most: 0,
        ..quick()
    };
    let target = service(|mut stream| async move {
        stream.write_all(&[7]).await.unwrap();
        stream.read_u8().await.unwrap();
        stream.write_all(&vec![7; 20 << 20]).await.unwrap();
    })
    .await;
    let (_pair, port) = Pair::one(WAYS[2], limits.clone(), target).await;
    let mut visitor = visit(port).await;
    visitor.read_u8().await.unwrap();
    sleep(limits.slow * 3 / 2).await;
    visitor.write_u8(1).await.unwrap();
    sleep(limits.slow / 3).await;
    soon(visitor.read_exact(&mut vec![0; 20 << 20])).await.unwrap();
}

#[tokio::test]
async fn a_half_closed_connection_ends_with_its_carrier() {
    let limits = Limits {
        slow: Duration::from_secs(1),
        silence: Duration::from_secs(2),
        keepalive: Duration::from_millis(500),
        ..quick()
    };
    let quiet = async || {
        service(|mut stream| async move {
            stream.read_to_end(&mut Vec::new()).await.unwrap();
            std::future::pending().await
        })
        .await
    };
    let (mut pair, port) = Pair::one(WAYS[2], limits.clone(), quiet().await).await;
    let mut visitor = visit(port).await;
    visitor.write_all(b"all").await.unwrap();
    visitor.shutdown().await.unwrap();
    until("the target has it", || pair.exit.rule(1).received == 3).await;
    sleep(limits.slow * 2).await;
    assert_eq!(pair.exit.rule(1).active, 1);
    pair.entry.kill();
    until("the target's connection ends", || pair.exit.rule(1).active == 0).await;

    let (pair, _) = Pair::one(WAYS[0], limits.clone(), quiet().await).await;
    let mut visitor = raw(&pair.entry, &pair.exit).await;
    visitor.write_all(&[tcp::OPEN, 0, 0, 0, 1]).await.unwrap();
    assert_eq!(soon(visitor.read_u8()).await.unwrap(), 0);
    visitor.write_all(b"all").await.unwrap();
    visitor.shutdown().await.unwrap();
    until("the target has it", || pair.exit.rule(1).received == 3).await;
    sleep(limits.slow * 2).await;
    assert_eq!(pair.exit.rule(1).active, 1);
    visitor.get_ref().0.set_zero_linger().unwrap();
    drop(visitor);
    until("the target's connection ends", || pair.exit.rule(1).active == 0).await;
}

#[tokio::test]
async fn a_paused_connection_ends_with_its_carrier() {
    let limits = Limits {
        slow: Duration::from_secs(1),
        silence: Duration::from_secs(2),
        keepalive: Duration::from_millis(500),
        ..quick()
    };
    let target = service(|mut stream| async move {
        stream.read_to_end(&mut Vec::new()).await.unwrap();
        while stream.write_all(&[7; 64 << 10]).await.is_ok() {}
    })
    .await;
    let (mut pair, port) = Pair::one(WAYS[2], limits.clone(), target).await;
    let mut paused = visit(port).await;
    paused.shutdown().await.unwrap();
    until("it counts as slow", || slow_places(&pair.entry) == 31).await;
    pair.exit.kill();
    until("the visitor's places are free", || {
        pair.entry.rule(1).active == 0 && slow_places(&pair.entry) == 32
    })
    .await;

    let target = service(|stream| async move {
        let _held = stream;
        std::future::pending().await
    })
    .await;
    let (pair, _) = Pair::one(WAYS[0], limits.clone(), target).await;
    let mut visitor = raw(&pair.entry, &pair.exit).await;
    visitor.write_all(&[tcp::OPEN, 0, 0, 0, 1]).await.unwrap();
    assert_eq!(soon(visitor.read_u8()).await.unwrap(), 0);
    while let Ok(written) = tokio::time::timeout(limits.slow, visitor.write_all(&[7; 64 << 10])).await {
        written.unwrap();
    }
    assert_eq!(pair.exit.rule(1).active, 1);
    visitor.get_ref().0.set_zero_linger().unwrap();
    drop(visitor);
    until("the target's place is free", || pair.exit.rule(1).active == 0).await;
}

#[tokio::test]
async fn another_protocol_is_refused_on_either_side() {
    let (pair, _) = Pair::one(WAYS[0], quick(), echo().await).await;
    let identity = |host: &Host| Identity::new(&std::fs::read(host.dir.path().join("key")).unwrap()).unwrap();
    let mut config = identity(&pair.entry).client(&pair.exit.key);
    config.alpn_protocols.clear();
    let socket = TcpStream::connect(pair.exit.address()).await.unwrap();
    let name = IpAddr::from([127, 0, 0, 1]).into();
    let mut client = TlsConnector::from(Arc::new(config)).connect(name, socket).await.unwrap();
    let _ = client.write_all(&[tcp::OPEN, 0, 0, 0, 1]).await;
    ended(&mut client).await;

    let mut dials = Host::new(quick());
    let mut other = Host::new(quick());
    introduce(&mut dials, &mut other, Transport::Tcp, [vec![], vec![]]);
    let keys: identity::Keys = Arc::default();
    keys.write().unwrap().insert(dials.key.clone());
    let mut config = identity(&other).server(keys);
    config.alpn_protocols.clear();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind(other.address()).await.unwrap();
    dials.start().await;
    let (socket, _) = soon(listener.accept()).await.unwrap();
    let mut server = soon(acceptor.accept(socket)).await.unwrap();
    ended(&mut server).await;
    assert_ne!(dials.peer(&other.key).link, LinkState::Up);
}

#[tokio::test]
async fn strangers_cannot_shut_a_known_peer_out() {
    let limits = Limits {
        pending: 4,
        handshake: Duration::from_secs(60),
        ..quick()
    };
    for way in [WAYS[0], WAYS[2]] {
        let (mut pair, port) = Pair::one(way, limits.clone(), echo().await).await;
        let mut other = Host::new(quick());
        introduce(&mut other, &mut pair.exit, Transport::Tcp, [vec![], vec![]]);
        pair.exit.reload().await;
        let taken = |exit: &Host| {
            let shared = &exit.running.as_ref().unwrap().1.shared;
            lock(&shared.gate.pending).get(&Gate::source(Ipv6Addr::LOCALHOST.into())).copied()
        };
        let mut strangers = Vec::new();
        for _ in 0..4 {
            strangers.push(TcpStream::connect(("::1", pair.exit.config.listen.unwrap())).await.unwrap());
        }
        until("the places are taken", || taken(&pair.exit) == Some(4)).await;
        pair.entry.kill();
        pair.entry.start().await;
        pair.up().await;
        heard(&mut visit(port).await, b"still welcome").await;
        assert_eq!(taken(&pair.exit), Some(4));
    }
}

#[tokio::test]
async fn a_quic_port_that_fails_is_opened_again() {
    let mut host = Host::new(quick());
    host.start().await;
    let failing: Arc<Mutex<Option<quinn::Endpoint>>> = Arc::default();
    let opened = failing.clone();
    let shared = host.running.as_ref().unwrap().1.shared.clone();
    let open = move || {
        let endpoint = quinn::Endpoint::client((IpAddr::from([127, 0, 0, 1]), 0).into())?;
        match lock(&opened).replace(endpoint.clone()) {
            None => Ok(endpoint),
            Some(_) => Err(io::ErrorKind::AddrInUse.into()),
        }
    };
    let first = open();
    let task = tokio::spawn(quic::keep(shared, 0, first, open));
    let close = || lock(&failing).as_ref().unwrap().close(0u32.into(), b"");
    sleep(Duration::from_millis(50)).await;
    assert_eq!(host.status().listen, ListenFaults::default());
    close();
    until("the fault shows", || host.status().listen.quic.is_some()).await;
    lock(&failing).take();
    until("the port is open again", || host.status().listen.quic.is_none()).await;
    task.abort();
}

#[tokio::test]
async fn little_is_kept_for_a_connection_nobody_has_looked_at() {
    let mut host = Host::new(Limits::default());
    host.start().await;
    let config = format!("{:?}", quic::server(&host.running.as_ref().unwrap().1.shared).unwrap());
    for expected in ["max_incoming: 256", "incoming_buffer_size: 16384", "incoming_buffer_size_total: 4194304"] {
        assert!(config.contains(expected), "{config}");
    }
}

#[test]
fn only_a_shortage_pauses_the_listener() {
    for (code, pauses) in [
        (libc::EMFILE, true),
        (libc::ENFILE, true),
        (libc::ENOBUFS, true),
        (libc::ENOMEM, true),
        (libc::ECONNABORTED, false),
        (libc::ECONNRESET, false),
        (libc::EINTR, false),
        (libc::EPROTO, false),
    ] {
        assert_eq!(tcp::exhausted(&io::Error::from_raw_os_error(code)), pauses, "{code}");
    }
}

#[test]
fn a_peer_cannot_write_lines_into_the_log() {
    let error = io::Error::other("closed by peer: a\r\nb\u{1b}[31m");
    assert_eq!(rules::plain(&error), "closed by peer: a  b [31m");
}
