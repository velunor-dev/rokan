//! The programs of these tests write down each call in `args`, with what lay in place for systemctl, and change nothing
//! but this: systemctl brings the interface up and down (see tests/tunnel.rs), `ip link delete` takes it away, `wg
//! syncconf` copies its file to `synced`, nft its rules to `table`. `wg show` prints what `public-key` and `dump` hold.
//! Every tunnel address answers a ping, except `SILENT`.
//!
//! macOS lets a socket for both families join a port that another has for IPv4 alone. Linux, where the agent runs, does
//! not, so only there a taken port is tried with both. A child that another test is starting holds a copy of a socket
//! until it runs its program, so `occupy` waits for a port that was just let go.

use std::net::Ipv4Addr;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use rokan_collect::tunnel::*;

use crate::manage::tunnel::tend;

use super::tunnel::{HOME, Host, UNIT, entry, exit, key, peer, rule, systemd};
use super::*;

pub(super) const OWN: Ipv4Addr = Ipv4Addr::new(10, 86, 0, 100);
pub(super) const SILENT: Ipv4Addr = Ipv4Addr::new(10, 86, 0, 99);
const CONF: &str = "etc/wireguard/rokan0.conf";
const LINK: &str = "sys/class/net/rokan0/flags";
const SECRET: &str = "UFJJVkFURSBQUklWQVRFIFBSSVZBVEUgUFJJVkFURSE=";
const FOREIGN: &str = "[Interface]\nPrivateKey = mine\n";

fn wg_key(n: u8) -> WireGuardKey {
    WireGuardKey::try_from(STANDARD.encode([n; 32])).unwrap()
}

fn wire(n: u8, rules: Vec<TunnelRule>) -> TunnelPeer {
    TunnelPeer {
        kind: TunnelKind::WireGuard {
            key: wg_key(n),
            address: Ipv4Addr::new(10, 86, 0, n),
        },
        dial: None,
        ..peer(n, rules)
    }
}

pub(super) fn routes(f: &Fixture, routes: &[(&str, &str, u32)]) {
    let number = |address: Ipv4Addr| u32::from_ne_bytes(address.octets());
    let mut text = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n".to_owned();
    for (interface, address, prefix) in routes {
        let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
        let (address, mask) = (number(address.parse().unwrap()), number(mask.into()));
        text += &format!("{interface}\t{address:08X}\t00000000\t0001\t0\t0\t0\t{mask:08X}\t0\t0\t0\n");
    }
    fs::write(f.dir.path().join("proc/net/route"), text).unwrap();
}

pub(super) fn tools(f: &Fixture) {
    systemd(f);
    for dir in ["etc/wireguard", "sys/class/net/rokan0", "sys/module/wireguard"] {
        fs::create_dir_all(f.dir.path().join(dir)).unwrap();
    }
    fs::write(f.dir.path().join("public-key"), String::from(wg_key(100))).unwrap();
    fs::write(
        f.dir.path().join("dump"),
        format!("{SECRET}\n{}\t(none)\t(none)\t10.86.0.1/32\t5\t1\t2\toff\n", String::from(wg_key(1))),
    )
    .unwrap();
    fake(
        &f.dir,
        "wg",
        &format!(
            r#"cd "$PATH"
[ "$1" = show ] || echo "wg $*" >> args
case "$1" in
  genkey) echo {SECRET} ;;
  pubkey) read -r key; [ "$key" = {SECRET} ] || exit 1; echo {} ;;
  set) if [ -e no-name ]; then echo "Name or service not known" >&2; exit 1; fi ;;
  syncconf) [ ! -e fail-sync ] || {{ echo "sync failed" >&2; exit 1; }}; /bin/cp -p "$3" synced ;;
  show) [ -e {LINK} ] || exit 1; /bin/cat "$3" ;;
esac"#,
            String::from(wg_key(100))
        ),
    );
    fake(
        &f.dir,
        "ip",
        r#"cd "$PATH"
echo "ip $*" >> args
if [ "$2 $3" = "route add" ] && [ -e taken ]; then echo "File exists" >&2; exit 2; fi
[ "$1" != link ] || /bin/rm sys/class/net/rokan0/flags"#,
    );
    fake(
        &f.dir,
        "nft",
        r#"cd "$PATH"
if [ "$1" = list ]; then [ -e table ]; else echo nft >> args; echo "$1" > table; fi"#,
    );
    fake(&f.dir, "wg-quick", "exit 1");
    fake(&f.dir, "timeout", "shift; exec \"$@\"");
}

fn host() -> Host {
    let host = Host::new();
    tools(&host.f);
    host
}

fn path(host: &Host, name: &str) -> PathBuf {
    host.f.dir.path().join(name)
}

fn mode(path: PathBuf) -> u32 {
    path.metadata().unwrap().permissions().mode() & 0o777
}

fn offer(host: &Host) -> Result<WireGuardOffer, ManageError> {
    let offer: TunnelOffer = host.ask(&ManageRequest::TunnelPrepare { peer: None })?;
    Ok(offer.wireguard)
}

const SYNC: &str = "wg syncconf rokan0 ROOT/etc/wireguard/rokan0.sync";
const ENABLE: &str = "enable wg-quick@rokan0.service: rokan0.conf";
const RESTART: &str = "restart wg-quick@rokan0.service: rokan0.conf";
const DISABLE: &str = "disable --now wg-quick@rokan0.service: rokan0.conf";
const RESET: &str = "reset-failed wg-quick@rokan0.service: rokan0.conf";

fn log(host: &Host) -> Vec<String> {
    let root = host.f.dir.path().to_str().unwrap();
    host.log().into_iter().map(|line| line.replace(root, "ROOT")).collect()
}

#[test]
fn the_file_has_what_a_peer_needs_and_no_text_of_others() {
    let host = host();
    let port = offer(&host).unwrap().port.unwrap();
    let udp = rule(
        2,
        Protocol::Udp,
        Side::Exit {
            address: Some(OWN.into()),
            port: 53,
        },
    );
    let mut first = wire(1, vec![exit(1, None), udp]);
    first.name = "a'; reboot; '".into();
    first.host = Some("$(reboot)".into());
    first.rules[0].service = Some(TunnelService {
        address: None,
        port: 80,
        name: Some("`reboot`".into()),
        unit: Some("reboot.service".into()),
    });
    let state = host.apply(0, first).unwrap();
    let dials = |n: u8, dial: &str| TunnelPeer {
        dial: Some(dial.into()),
        ..wire(n, vec![entry(1, 8000 + u16::from(n))])
    };
    let state = host.apply(state.revision, dials(2, "vpn.example.com:23456")).unwrap();
    host.apply(state.revision, dials(3, "[2001:db8::1]:23457")).unwrap();
    let (one, two, three) = (wg_key(1), wg_key(2), wg_key(3));
    let [one, two, three] = [one, two, three].map(String::from);
    let table = "add table inet rokan0; delete table inet rokan0; table inet rokan0 { \
        chain prerouting { type filter hook prerouting priority -150; policy accept; \
        iifname != \"rokan0\" accept; ct direction reply accept; \
        ct state related icmp type { destination-unreachable, time-exceeded, parameter-problem } accept; \
        ip daddr != 10.86.0.100 drop; icmp type echo-request accept; \
        ip saddr 10.86.0.1 tcp dport 80 accept; ip saddr 10.86.0.1 udp dport 53 accept; drop; }; \
        chain forward { type filter hook forward priority -10; policy accept; \
        iifname \"rokan0\" tcp flags syn tcp option maxseg size set rt mtu; oifname \"rokan0\" tcp flags syn tcp option maxseg size set rt mtu; }; }";
    let peers = format!(
        "[Peer]
PublicKey = {one}
AllowedIPs = 10.86.0.1/32
PersistentKeepalive = 0
[Peer]
PublicKey = {two}
AllowedIPs = 10.86.0.2/32
PersistentKeepalive = 25
[Peer]
PublicKey = {three}
AllowedIPs = 10.86.0.3/32
Endpoint = [2001:db8::1]:23457
PersistentKeepalive = 25
"
    );
    assert_eq!(
        host.read(CONF).unwrap(),
        format!(
            "# rokan-agent managed
[Interface]
PrivateKey = {SECRET}
Address = 10.86.0.100/32
ListenPort = {port}
PreUp = nft '{table}'
PostDown = nft 'add table inet rokan0; delete table inet rokan0'
PostUp = WG_ENDPOINT_RESOLUTION_RETRIES=2 timeout 5 wg set rokan0 peer {two} endpoint vpn.example.com:23456 || true
{peers}"
        )
    );
    assert_eq!(host.read("table").unwrap(), format!("{table}\n"));
    assert_eq!(
        host.read("synced").unwrap(),
        format!(
            "# rokan-agent managed\n[Interface]\nPrivateKey = {SECRET}\nListenPort = {port}\n{}",
            peers.replace("Endpoint = [2001:db8::1]:23457\n", "")
        ),
        "the address at which a peer answers now is not replaced"
    );
    assert_eq!(dialed(&host), [2, 3]);
    assert_eq!((mode(path(&host, CONF)), mode(path(&host, "synced"))), (0o600, 0o600));
    assert!(host.read("etc/wireguard/rokan0.sync").is_none());
}

#[test]
fn a_change_keeps_the_interface_up() {
    let host = host();
    offer(&host).unwrap();
    host.log();
    let state = host.apply(0, wire(1, vec![exit(1, None)])).unwrap();
    assert_eq!(log(&host), [ENABLE, RESTART]);
    assert!(state.wireguard.as_ref().unwrap().up);

    routes(&host.f, &[("eth0", "10.86.0.9", 32), ("rokan0", "10.86.0.1", 32), ("rokan0", "10.86.0.8", 32)]);
    let state = host.apply(state.revision, wire(2, vec![])).unwrap();
    let route = |action: &str, n: u8| format!("ip -4 route {action} 10.86.0.{n}/32 dev rokan0");
    assert_eq!(log(&host), [ENABLE, SYNC, &route("add", 2), &route("del", 8), "nft"]);
    routes(&host.f, &[("rokan0", "10.86.0.1", 32), ("rokan0", "10.86.0.2", 32)]);
    let state = host.remove(state.revision, key(1), None).unwrap();
    assert_eq!(log(&host), [ENABLE, SYNC, &route("del", 1), "nft"]);
    assert!(!host.read("table").unwrap().contains("10.86.0.1 "));

    let state = host.apply(state.revision, peer(3, vec![entry(1, 8080)])).unwrap();
    assert!(!log(&host).iter().any(|line| line.contains("rokan0.service") || line.contains("wg ")));
    assert_eq!(host.config().unwrap().peers.len(), 1, "the process sees direct peers only");
    let state = host.apply(state.revision, wire(3, vec![])).unwrap();
    assert!(host.config().is_none(), "the peer has changed its kind");
    assert_eq!(state.tunnels.len(), 2);
}

#[test]
fn one_kind_does_not_hold_up_the_other() {
    let host = host();
    host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap();
    host.apply(host.revision(), wire(2, vec![])).unwrap();
    let state = host.apply(host.revision(), wire(3, vec![])).unwrap();
    assert!(state.tunnels[0].status.is_some(), "the process is asked, though nothing is new to it");
    let config = host.config();
    host.log();
    let touches = |lines: &[String], name: &str| lines.iter().any(|line| line.contains(name));

    host.answer("not a status\n");
    let state = host.remove(host.revision(), key(2), None).unwrap();
    assert_eq!((state.tunnels.len(), &state.tunnels[0].status, host.config()), (2, &None, config));
    assert!(!touches(&log(&host), "rokan-tunnel.service:"));
    host.apply(host.revision(), wire(1, vec![])).unwrap();
    assert!(host.config().is_none());

    host.answer(&super::tunnel::status(crate::VERSION, 0));
    host.apply(host.revision(), peer(1, vec![])).unwrap();
    let state = host.apply(host.revision(), peer(4, vec![])).unwrap();
    host.log();
    host.refuse("no such luck");
    host.apply(state.revision, wire(1, vec![])).unwrap_err();
    let synced = log(&host).iter().filter(|line| *line == SYNC).count();
    assert_eq!(synced, 1, "the first failure ends a change of both, and only the rollback goes on");

    fs::write(path(&host, CONF), FOREIGN).unwrap();
    host.apply(host.revision(), peer(4, vec![entry(1, 8081)])).unwrap();
    host.remove(host.revision(), key(4), None).unwrap();
}

fn named(n: u8) -> TunnelPeer {
    TunnelPeer {
        dial: Some(format!("vpn{n}.example.com:1")),
        ..wire(n, vec![])
    }
}

fn dialed(host: &Host) -> Vec<u8> {
    let log = log(host);
    let start = |n: u8| format!("wg set rokan0 peer {} endpoint ", String::from(wg_key(n)));
    (1..=3).filter(|n| log.iter().any(|line| line.starts_with(&start(*n)))).collect()
}

#[test]
fn a_change_dials_only_its_own_peer() {
    let host = host();
    host.apply(0, named(1)).unwrap();
    assert_eq!(dialed(&host), [1]);
    host.apply(host.revision(), named(2)).unwrap();
    assert_eq!(dialed(&host), [2]);
    let keepalives = || host.read("synced").unwrap().matches("PersistentKeepalive = 25\n").count();
    assert_eq!(keepalives(), 2);
    fs::write(path(&host, "no-name"), "").unwrap();
    host.apply(host.revision(), wire(3, vec![])).unwrap();
    let before = host.list();
    let Err(ManageError::Failed { message }) = host.apply(before.revision, named(3)) else {
        panic!("a peer that cannot be found is not set up")
    };
    assert_eq!((message.as_str(), host.list()), ("Name or service not known\n", before));
    host.log();
    let other = TunnelKind::WireGuard {
        key: wg_key(9),
        address: Ipv4Addr::new(10, 86, 0, 2),
    };
    let other = TunnelPeer {
        kind: other,
        rules: vec![exit(1, None)],
        ..named(2)
    };
    let table = host.read("table");
    host.apply(host.revision(), other.clone()).unwrap_err();
    let synced = log(&host).iter().filter(|line| *line == SYNC).count();
    assert_eq!(
        synced, 1,
        "the peer that works goes only after the new name was found, so this was the rollback"
    );
    fs::remove_file(path(&host, LINK)).unwrap();
    host.apply(host.revision(), other).unwrap_err();
    assert_eq!(host.read("table"), table, "the name of the old peer is unknown as well, but its rules are back");
    host.log();
    host.apply(host.revision(), wire(1, vec![])).unwrap();
    assert_eq!((dialed(&host), keepalives()), (vec![], 1));
}

#[test]
fn a_failed_start_puts_the_old_state_back() {
    let host = host();
    offer(&host).unwrap();
    let before = host.list();
    fs::write(path(&host, "fail-start"), "").unwrap();
    let error = host.apply(0, wire(1, vec![])).unwrap_err();
    assert!(matches!(&error, ManageError::Failed { message } if message == "wg-quick failed\n"), "{error:?}");
    assert_eq!(host.list(), before);
    assert!(host.read(CONF).is_none() && host.read(LINK).is_none());
    assert_eq!(
        log(&host)[2..],
        [ENABLE, RESTART, DISABLE, RESET, "nft"],
        "the rules and the failure of the unit go as well"
    );

    fs::remove_file(path(&host, "fail-start")).unwrap();
    host.begin().unwrap();
    let before = host.apply(0, wire(1, vec![exit(1, None)])).unwrap();
    let content = host.read(CONF);
    host.log();
    fs::write(path(&host, "fail-sync"), "").unwrap();
    host.apply(before.revision, wire(2, vec![])).unwrap_err();
    assert_eq!(log(&host), [ENABLE, SYNC, ENABLE, SYNC]);
    assert_eq!((host.list(), host.read(CONF)), (before.clone(), content.clone()));
    assert!(host.read("etc/wireguard/rokan0.sync").is_none());
    fs::remove_file(path(&host, "fail-sync")).unwrap();
    tend(host.manager()).unwrap();
    assert_eq!(log(&host)[..2], [ENABLE, SYNC], "the rollback failed and is made up for");
    let blocked = path(&host, "data/tunnels/state.fail-write");
    fs::write(&blocked, "").unwrap();
    host.apply(before.revision, wire(2, vec![])).unwrap_err();
    host.remove(before.revision, key(1), None).unwrap_err();
    fs::remove_file(blocked).unwrap();
    assert_eq!((host.list(), host.read(CONF)), (before, content));
}

fn occupy(any: &str, port: u16) -> std::net::UdpSocket {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match std::net::UdpSocket::bind((any, port)) {
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            bound => return bound.unwrap(),
        }
    }
}

#[test]
fn a_start_that_failed_names_a_port_that_is_taken() {
    let families: &[_] = if cfg!(target_os = "linux") { &["0.0.0.0", "::"] } else { &["::"] };
    let host = host();
    let port = offer(&host).unwrap().port.unwrap();
    let before = host.list();
    for &any in families {
        let other = occupy(any, port);
        fs::write(path(&host, "fail-start"), "").unwrap();
        host.log();
        let error = host.apply(before.revision, wire(1, vec![])).unwrap_err();
        assert_eq!(
            error,
            ManageError::Listen {
                port,
                fault: ListenFault::PortInUse
            },
            "{any}"
        );
        assert_eq!(host.list(), before);
        assert!(host.read(CONF).is_none() && host.read(LINK).is_none());
        assert_eq!(log(&host), [ENABLE, RESTART, DISABLE, RESET, "nft"], "{any}");
        drop(other);
    }
    fs::remove_file(path(&host, "fail-start")).unwrap();
    let _other = occupy("0.0.0.0", port);
    host.apply(before.revision, wire(1, vec![])).unwrap();
}

#[test]
fn a_route_of_someone_else_stays() {
    let host = host();
    let before = host.apply(0, wire(1, vec![exit(1, None)])).unwrap();
    let (content, table) = (host.read(CONF), host.read("table"));
    routes(&host.f, &[("eth0", "10.86.0.2", 32), ("rokan0", "10.86.0.1", 32)]);
    fs::write(path(&host, "taken"), "").unwrap();
    host.log();
    let error = host.apply(before.revision, wire(2, vec![exit(1, None)])).unwrap_err();
    assert!(matches!(&error, ManageError::Failed { message } if message == "File exists\n"), "{error:?}");
    let steps = log(&host);
    let touched: Vec<_> = steps.iter().filter(|line| line.starts_with("ip ")).collect();
    assert_eq!(touched, ["ip -4 route add 10.86.0.2/32 dev rokan0"]);
    assert_eq!((host.list(), host.read(CONF), host.read("table")), (before, content, table));
    assert!(!host.read("synced").unwrap().contains("10.86.0.2/32"));
}

#[test]
fn an_unmarked_file_is_never_touched() {
    let host = host();
    fs::write(path(&host, CONF), FOREIGN).unwrap();
    assert_eq!(host.apply(0, wire(1, vec![])).unwrap_err(), ManageError::Conflict);
    host.begin().unwrap();
    fs::remove_file(path(&host, CONF)).unwrap();
    fs::write(path(&host, LINK), "0x10d1\n").unwrap();
    fs::write(path(&host, "public-key"), String::from(wg_key(7))).unwrap();
    assert_eq!(host.apply(0, wire(1, vec![])).unwrap_err(), ManageError::Conflict);
    host.begin().unwrap();
    assert!(host.read(CONF).is_none() && host.read(LINK).is_some());
    assert!(!host.log().iter().any(|line| line.contains("rokan0")));
}

#[test]
fn a_tunnel_whose_interface_is_another_now_is_not_changed() {
    let host = host();
    let before = host.apply(0, wire(1, vec![])).unwrap();
    host.log();
    for (name, other) in [(CONF, FOREIGN.to_owned()), ("public-key", String::from(wg_key(7)))] {
        let ours = host.read(name).unwrap();
        fs::write(path(&host, name), &other).unwrap();
        assert_eq!(host.apply(before.revision, wire(2, vec![])).unwrap_err(), ManageError::Conflict, "{name}");
        assert_eq!(host.remove(before.revision, key(1), None).unwrap_err(), ManageError::Conflict, "{name}");
        assert_eq!(host.begin(), Err(ManageError::Conflict), "{name}");
        assert_eq!(offer(&host).unwrap().support, WireGuardSupport::Foreign, "{name}");
        assert_eq!((host.list().tunnels, host.read(name).unwrap()), (before.tunnels.clone(), other), "{name}");
        assert_eq!(log(&host), [] as [&str; 0], "{name}");
        fs::write(path(&host, name), ours).unwrap();
    }
    fs::write(path(&host, "public-key"), "(none)\n").unwrap();
    let state = host.remove(before.revision, key(1), None).unwrap();
    assert!(state.tunnels.is_empty() && host.read(LINK).is_none(), "without a key the file decides");
}

#[test]
fn the_last_peer_takes_the_interface_along() {
    let host = host();
    for stays in [false, true] {
        let state = host.apply(host.revision(), wire(1, vec![])).unwrap();
        host.log();
        if stays {
            fs::write(path(&host, "stays"), "").unwrap();
        }
        let after = host.remove(state.revision, key(1), None).unwrap();
        let mut steps = vec![DISABLE, RESET, "ip link delete dev rokan0", "nft"];
        if !stays {
            steps.remove(2);
        }
        assert_eq!(log(&host), steps);
        assert!(host.read(CONF).is_none() && host.read(LINK).is_none());
        let own = |state: TunnelState| state.wireguard.map(|own| (own.key, own.address, own.port));
        assert_eq!(own(after.clone()), own(state), "the host keeps what is its own");
        assert!(!after.wireguard.unwrap().up);
    }
}

#[test]
fn what_is_taken_away_by_hand_comes_back() {
    let host = host();
    let state = host.apply(0, wire(1, vec![])).unwrap();
    let content = host.read(CONF);
    host.log();
    for (gone, down, steps) in [
        (LINK, false, vec![ENABLE, RESTART]),
        (LINK, true, vec![ENABLE, "ip link delete dev rokan0", RESTART]),
        (CONF, false, vec![ENABLE, SYNC, "ip -4 route add 10.86.0.1/32 dev rokan0", "nft"]),
    ] {
        fs::remove_file(path(&host, gone)).unwrap();
        if down {
            fs::write(path(&host, gone), "0x90\n").unwrap();
        }
        let shown = host.list();
        assert!(!shown.wireguard.unwrap().up, "{gone} {down}");
        assert_eq!(shown.tunnels[0].status.is_some(), gone == CONF, "{gone}");
        assert_eq!(offer(&host).unwrap().support, WireGuardSupport::Ready, "{gone}");
        host.apply(host.revision(), wire(1, vec![])).unwrap();
        assert_eq!(log(&host), steps, "{gone}");
        assert_eq!((host.read(CONF), host.list().wireguard.unwrap().up), (content.clone(), true));
    }
    assert!(host.revision() > state.revision);
    fs::remove_file(path(&host, CONF)).unwrap();
    host.remove(host.revision(), key(1), None).unwrap();
    assert!(host.read(LINK).is_none());
}

#[test]
fn support_says_what_is_missing() {
    use WireGuardSupport::*;
    type Case = (&'static str, fn(&Host), WireGuardSupport);
    let module = |host: &Host, list: &str, text: &str| {
        fs::remove_dir(path(host, "sys/module/wireguard")).unwrap();
        fs::create_dir_all(path(host, "proc/sys/kernel")).unwrap();
        fs::write(path(host, "proc/sys/kernel/osrelease"), "6.1.0\n").unwrap();
        fs::create_dir_all(path(host, "lib/modules/6.1.0")).unwrap();
        fs::write(path(host, "lib/modules/6.1.0").join(list), text).unwrap();
    };
    for (list, text, support) in [
        (
            "modules.dep",
            "kernel/drivers/net/wireguard/wireguard.ko.xz: kernel/net/ipv4/udp_tunnel.ko.xz\n",
            Ready,
        ),
        ("modules.builtin", "kernel/drivers/net/wireguard/wireguard.ko\n", Ready),
        ("modules.dep", "kernel/drivers/net/dummy.ko:\n", Kernel),
        ("modules.other", "kernel/drivers/net/wireguard/wireguard.ko\n", Kernel),
    ] {
        let host = host();
        module(&host, list, text);
        assert_eq!(offer(&host).unwrap().support, support, "{list} {text}");
    }
    let cases: [Case; 7] = [
        ("everything is there", |_| {}, Ready),
        ("no wg", |host| fs::remove_file(path(host, "wg")).unwrap(), Tools),
        ("no wg-quick", |host| fs::remove_file(path(host, "wg-quick")).unwrap(), Tools),
        ("no ip", |host| fs::remove_file(path(host, "ip")).unwrap(), Tools),
        ("no nft", |host| fs::remove_file(path(host, "nft")).unwrap(), Tools),
        ("a file of someone else", |host| fs::write(path(host, CONF), FOREIGN).unwrap(), Foreign),
        ("an interface of someone else", |host| fs::write(path(host, LINK), "0x90\n").unwrap(), Foreign),
    ];
    for (name, prepare, support) in cases {
        let host = host();
        prepare(&host);
        let offered = offer(&host).unwrap();
        assert_eq!(offered.support, support, "{name}");
        assert_eq!(
            (offered.port.is_some(), offered.key.is_some()),
            (matches!(support, Ready | Tools), support == Ready),
            "{name}"
        );
        let refused = match support {
            Ready => continue,
            Foreign => ManageError::Conflict,
            _ => ManageError::UNAVAILABLE,
        };
        assert_eq!(host.apply(0, wire(1, vec![])).unwrap_err(), refused, "{name}");
    }
}

#[test]
fn an_offer_has_a_port_of_its_own_and_the_routes_nearby() {
    let host = host();
    routes(
        &host.f,
        &[
            ("eth0", "0.0.0.0", 0),
            ("eth1", "10.0.0.0", 8),
            ("eth1", "10.80.0.0", 12),
            ("docker0", "10.86.7.0", 24),
            ("docker1", "172.17.0.0", 16),
            ("tun0", "10.8.0.1", 32),
            ("rokan0", "10.86.0.1", 32),
        ],
    );
    fs::rename(path(&host, "wg"), path(&host, "no-wg")).unwrap();
    let before = offer(&host).unwrap();
    fs::rename(path(&host, "no-wg"), path(&host, "wg")).unwrap();
    let whole: TunnelOffer = host.ask(&ManageRequest::TunnelPrepare { peer: None }).unwrap();
    let first = &whole.wireguard;
    assert_eq!((before.port, before.key), (first.port, None), "the port is known before the tools are there");
    assert!((20000..60000).contains(&first.port.unwrap()) && first.port != Some(whole.port));
    assert_eq!((first.key.clone(), first.address), (Some(wg_key(100)), None));
    assert_eq!(first.networks, ["10.80.0.0/12", "10.86.7.0/24", "10.8.0.1"].map(|text| text.parse().unwrap()));
    assert_eq!(offer(&host).unwrap(), *first);
    assert_eq!(host.list().wireguard, None, "there is no address yet");
    host.apply(0, wire(1, vec![])).unwrap();
    assert_eq!(offer(&host).unwrap().address, Some(OWN));
    assert_eq!(mode(path(&host, "data/tunnels/wireguard")), 0o600);
}

#[test]
fn another_own_address_is_refused() {
    let host = host();
    let apply = |peer: TunnelPeer, address: Option<Ipv4Addr>| {
        host.state(&ManageRequest::TunnelApply {
            revision: host.revision(),
            peer,
            address,
        })
    };
    let other = Ipv4Addr::new(10, 87, 0, 1);
    for (what, peer, address) in [
        ("none", wire(1, vec![]), None),
        ("one for a direct tunnel", peer(1, vec![]), Some(OWN)),
        ("one outside of the ranges", wire(1, vec![]), Some(Ipv4Addr::new(10, 96, 0, 1))),
        ("that of the peer", wire(100, vec![]), Some(OWN)),
    ] {
        assert_eq!(apply(peer, address).unwrap_err(), ManageError::Invalid, "{what}");
    }
    assert_eq!(host.list().wireguard, None, "a refused one is not kept");
    apply(wire(1, vec![]), Some(OWN)).unwrap();
    assert_eq!(apply(wire(2, vec![]), Some(other)).unwrap_err(), ManageError::Invalid);
    host.remove(host.revision(), key(1), None).unwrap();
    assert_eq!(apply(wire(1, vec![]), Some(other)).unwrap_err(), ManageError::Invalid, "also without a peer");
}

#[test]
fn a_peer_that_cannot_work_is_refused() {
    let host = host();
    let port = offer(&host).unwrap().port.unwrap();
    host.apply(0, wire(1, vec![entry(1, 8080)])).unwrap();
    host.apply(host.revision(), peer(2, vec![entry(1, 8081)])).unwrap();
    let kind = |key: u8, address: [u8; 4]| TunnelPeer {
        kind: TunnelKind::WireGuard {
            key: wg_key(key),
            address: address.into(),
        },
        ..wire(3, vec![])
    };
    let dial = |dial: &str| TunnelPeer {
        dial: Some(dial.into()),
        ..wire(3, vec![])
    };
    for (what, peer) in [
        ("our own WireGuard key", kind(100, [10, 86, 0, 3])),
        ("the key of another peer", kind(1, [10, 86, 0, 3])),
        ("the address of another peer", kind(3, [10, 86, 0, 1])),
        ("an address outside of the ranges", kind(3, [10, 0, 0, 1])),
        ("a line in the dial address", dial("192.0.2.1:1\nPostUp = reboot")),
        ("a dial address without a port", dial("192.0.2.1")),
        ("the entry port of the same kind", wire(3, vec![entry(1, 8080)])),
        ("the entry port of the other kind", wire(3, vec![entry(1, 8081)])),
        ("the port of WireGuard", wire(3, vec![entry(1, port)])),
        ("the port of WireGuard for a direct tunnel", peer(3, vec![entry(1, port)])),
        ("another address than that of the tunnel", wire(3, vec![exit(1, Some("127.0.0.1"))])),
        ("a rule number twice", wire(3, vec![exit(1, None), exit(1, None)])),
    ] {
        assert_eq!(host.apply(host.revision(), peer).unwrap_err(), ManageError::Invalid, "{what}");
    }
}

#[test]
fn a_key_is_on_no_command_line() {
    let host = host();
    let mut replies = format!("{:?}", offer(&host).unwrap());
    fs::write(path(&host, "dump"), format!("{SECRET}\t{}\t1\toff\n", String::from(wg_key(100)))).unwrap();
    for n in [1, 2] {
        replies += &format!("{:?}", host.apply(host.revision(), wire(n, vec![])).unwrap());
    }
    replies += &format!("{:?}", host.list());
    replies += &host.read("data/tunnels/state.json").unwrap();
    let log = host.log().join("\n");
    assert!(log.contains("wg genkey\nwg pubkey\n") && log.contains("wg syncconf"), "{log}");
    assert!(!log.contains(SECRET) && !replies.contains(SECRET));

    let stored = path(&host, "data/tunnels/wireguard");
    fs::write(&stored, format!("{SECRET}x")).unwrap();
    let lost = |state: &str| {
        let offered = offer(&host).unwrap();
        assert_eq!((offered.support, offered.port, offered.key), (WireGuardSupport::Lost, None, None), "{state}");
        let Err(ManageError::Failed { message }) = host.apply(host.revision(), wire(3, vec![])) else {
            panic!("{state}")
        };
        assert!(message.contains("data/tunnels/wireguard") && !message.contains(SECRET), "{message}");
        host.apply(host.revision(), peer(4, vec![])).unwrap();
    };
    lost("damaged");
    fs::remove_file(&stored).unwrap();
    lost("missing");
    assert!(!stored.exists(), "a lost key is not replaced");
}

#[test]
fn a_table_that_others_removed_comes_back() {
    let host = host();
    host.begin().unwrap();
    host.apply(0, wire(1, vec![])).unwrap();
    host.log();
    tend(host.manager()).unwrap();
    assert_eq!(log(&host), [] as [&str; 0]);
    fs::remove_file(path(&host, "table")).unwrap();
    fs::remove_file(path(&host, "data/tunnels/wireguard")).unwrap();
    tend(host.manager()).unwrap();
    assert!(host.read(CONF).unwrap().contains(host.read("table").unwrap().trim_end()));
    fs::remove_file(path(&host, "table")).unwrap();
    fs::remove_file(path(&host, LINK)).unwrap();
    tend(host.manager()).unwrap();
    assert!(host.read(LINK).is_none(), "an interface that was taken down stays down");
}

#[test]
fn a_silent_peer_is_dialed_anew() {
    let host = host();
    host.begin().unwrap();
    host.apply(0, named(1)).unwrap();
    host.apply(host.revision(), named(2)).unwrap();
    let dial = Some("192.0.2.1:1".into());
    host.apply(host.revision(), TunnelPeer { dial, ..wire(3, vec![]) }).unwrap();
    fs::write(path(&host, "table"), "").unwrap();
    let ago = |seconds: [u64; 3]| {
        let row = |(n, seconds): (u8, u64)| format!("{}\t(none)\t(none)\t(none)\t{}\t1\t2\t25\n", String::from(wg_key(n)), crate::now() - seconds);
        let rows: String = (1..).zip(seconds).map(row).collect();
        fs::write(path(&host, "dump"), format!("{SECRET}\n{rows}")).unwrap();
        host.log();
    };
    ago([10, 170, 170]);
    tend(host.manager()).unwrap();
    assert_eq!(log(&host), [] as [&str; 0]);
    ago([10, 200, 1000]);
    tend(host.manager()).unwrap();
    assert_eq!(dialed(&host), [2, 3]);
    ago([200, 200, 10]);
    fs::write(path(&host, "no-name"), "").unwrap();
    fs::remove_file(path(&host, "table")).unwrap();
    tend(host.manager()).unwrap_err();
    assert_eq!(dialed(&host), [1, 2], "each is tried");
    assert!(host.read("table").is_some(), "a name that is unknown does not leave the ports open");

    fs::write(path(&host, "dump"), format!("{SECRET}\n")).unwrap();
    tend(host.manager()).unwrap();
    assert_eq!(dialed(&host), [0; 0], "a peer that was taken away by hand does not come back in part");
    ago([200, 200, 200]);
    fs::write(path(&host, "public-key"), String::from(wg_key(9))).unwrap();
    assert_eq!(tend(host.manager()), Err(ManageError::Conflict));
    assert_eq!(dialed(&host), [0; 0], "an interface that is not ours is left alone");
}

#[test]
fn a_name_that_is_unknown_keeps_no_other_tunnel_down() {
    let host = host();
    host.apply(0, named(1)).unwrap();
    host.apply(host.revision(), wire(2, vec![])).unwrap();
    fs::write(path(&host, "no-name"), "").unwrap();
    fs::remove_file(path(&host, LINK)).unwrap();
    host.begin().unwrap_err();
    assert!(host.read(LINK).is_some());
    host.apply(host.revision(), wire(2, vec![exit(1, None)])).unwrap();
}

#[test]
fn a_ping_and_the_handshake_say_how_a_peer_is() {
    let host = host();
    let silent = |n: u8| TunnelPeer {
        kind: TunnelKind::WireGuard {
            key: wg_key(n),
            address: SILENT,
        },
        ..wire(n, vec![exit(1, None)])
    };
    let row = |n: u8, handshake: u64| {
        let key = String::from(wg_key(n));
        format!("{key}\t(none)\t192.0.2.1:5\t10.86.0.{n}/32\t{handshake}\t123\t45\t25\n")
    };
    host.apply(0, wire(1, vec![exit(1, None)])).unwrap();
    let recent = crate::now() - 100;
    for (peer, handshake, link, rtt) in [
        (wire(2, vec![]), 1700000000, LinkState::Up, Some(700)),
        (silent(2), 0, LinkState::Connecting, None),
        (silent(2), 1700000000, LinkState::Unreachable, None),
        (silent(2), recent, LinkState::Up, None),
    ] {
        host.apply(host.revision(), peer).unwrap();
        fs::write(path(&host, "dump"), format!("{SECRET}\tpublic\t1\toff\n{}{}", row(1, 5), row(2, handshake))).unwrap();
        let state = host.list();
        assert_eq!(state.tunnels[0].status.as_ref().unwrap().link, LinkState::Up);
        assert_eq!(
            state.tunnels[1].status,
            Some(PeerStatus {
                key: key(2),
                link,
                down: None,
                handshake: (handshake != 0).then_some(handshake),
                rtt,
                rules: vec![],
                traffic: Some(Traffic { received: 123, sent: 45 }),
            })
        );
    }
    fs::write(path(&host, "dump"), format!("{SECRET}\tpublic\t1\toff\n{}", row(1, 5))).unwrap();
    assert_eq!(host.list().tunnels[1].status, None, "the interface does not have this peer");
    fs::remove_file(path(&host, LINK)).unwrap();
    assert_eq!(host.list().tunnels[0].status, None);
}

#[test]
fn the_kept_state_is_taken_up_without_direct_peers() {
    let host = host();
    host.apply(0, wire(1, vec![exit(1, None)])).unwrap();
    let before = host.apply(host.revision(), peer(2, vec![])).unwrap();
    let offered = offer(&host).unwrap();
    let (left, state) = (path(&host, "etc/wireguard/rokan0"), path(&host, "data/tunnels"));
    let saved = fs::read(state.join("state.json")).unwrap();
    fs::remove_file(path(&host, UNIT)).unwrap();
    fs::remove_dir_all(path(&host, HOME)).unwrap();
    fs::rename(&state, &left).unwrap();
    host.log();
    fs::write(left.join("state.json"), "{").unwrap();
    host.begin().unwrap_err();
    offer(&host).unwrap_err();
    assert!(!state.join("key").exists() && host.log().is_empty(), "nothing begins anew");
    fs::write(left.join("state.json"), &saved).unwrap();

    host.begin().unwrap();
    let steps = log(&host);
    assert!(steps.contains(&SYNC.to_owned()) && !steps.contains(&RESTART.to_owned()), "{steps:?}");
    let after = host.list();
    assert!(after.revision > before.revision);
    assert_eq!(after.tunnels.len(), 1);
    assert_eq!(after.tunnels[0].peer, before.tunnels[0].peer);
    assert_eq!((&after.key, after.port, &after.wireguard), (&before.key, before.port, &before.wireguard));
    assert_eq!(offer(&host).unwrap(), offered);
    assert!(!left.exists());
    assert_eq!(["key", "wireguard", "state.json"].map(|name| mode(state.join(name))), [0o600; 3]);

    for name in ["", "key", "wireguard"] {
        fs::create_dir(&left).unwrap();
        for file in ["key", "wireguard"] {
            fs::copy(state.join(file), left.join(file)).unwrap();
        }
        fs::write(left.join("state.json"), &saved).unwrap();
        if !name.is_empty() {
            fs::remove_file(state.join(name)).unwrap();
        }
        host.begin().unwrap();
        assert!(!name.is_empty() || host.revision() == after.revision, "what is complete is not taken up again");
        assert_eq!((host.list().tunnels, offer(&host).unwrap()), (after.tunnels.clone(), offered.clone()), "{name}");
        assert!(!left.exists());
    }
}
