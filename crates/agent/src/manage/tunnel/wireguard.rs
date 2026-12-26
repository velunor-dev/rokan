//! The WireGuard tunnels of this server. All of them are peers of one interface, `rokan0`, which the distribution's
//! `wg-quick@rokan0` makes from /etc/wireguard/rokan0.conf, so they need neither the agent nor a process of ours. The
//! file is written from the state and never read back.
//!
//! While the interface is up a change touches only what differs. `wg syncconf` leaves the sessions of the other peers
//! alone, but knows neither routes nor rules, so those are set besides. A route is only ever added, so the change fails
//! if the address has one elsewhere, as wg-quick does. `wg syncconf` does not know the settings of wg-quick
//! either, so it gets a file without them, in the same directory because AppArmor lets wg read nowhere else. An
//! interface that is down is brought up by a restart of the unit: to systemd it is still up after a `wg-quick down` by
//! hand, and a start would do nothing. One that exists but is down, as wg-quick leaves it when it is killed halfway, is
//! deleted before, because wg-quick refuses it.
//!
//! wg-quick says why it failed in the language of the server, and only to the journal. So whether another program has the
//! port is asked after a start that failed. An interface that is up all the same would have the port itself.
//!
//! A unit whose start failed counts as failed until someone says otherwise, also once it is disabled, and the server as
//! degraded with it. So the end of the last tunnel resets it. A unit that is simply gone cannot be reset, which systemd
//! calls an error and we do not. Our file goes last: it is what says that the rest is ours, and an interrupted cleanup
//! is finished at the next start.
//!
//! The key of an interface says whose it is, also when our file is there: without the file only that was lost, and it is
//! written again. Our file says it where there is no key. Anything else of that name is left alone, and nothing that
//! concerns a tunnel changes until it is gone.
//!
//! The port is chosen first, as a confirmation names it before the tools are installed that make the key. The address
//! comes with the first tunnel. All of it stays (`Own`). An address becomes a route of this server, so it has to be in
//! one of the ranges for tunnels. A service is reached at our tunnel address, so an exit cannot name another one. The
//! kernel prints the addresses of its routes as numbers of its own byte order.
//!
//! `table` lets a peer reach the ports of its exit rules at our tunnel address and nothing else, whatever other firewall
//! there is. It looks at a packet before any address translation, so what counts is where the peer sent it: a port that
//! a container publishes needs a rule like any other, and a redirect or a forward opens nothing by itself. Every packet
//! of a connection that the peer began is looked at, so a rule that is taken away ends its connections. The segment
//! size is lowered for forwarded connections, whose ends do not know the smaller packets of the tunnel. The table is one
//! line, as wg-quick reads the file by lines, and there nft wants a semicolon after each chain. It is made before the
//! interface has a peer and goes after the interface, so there is no moment without it. To delete a table that is not
//! there is an error, which would end wg-quick halfway, so it is added first.
//!
//! An `Endpoint` with a name that cannot be looked up makes wg refuse the whole file, so one server that is gone would
//! keep every tunnel down from the next boot on. So the file has an `Endpoint` only where the address is known, and a
//! command for each name, which may fail alone and has to be done soon, as a server for names that does not answer
//! takes long. While the interface is up wg is given no `Endpoint` at all: it would replace the address at which a peer
//! that has moved answers. A change dials only the peer that it is about. While the interface is up it dials before it
//! changes the interface, so that what works stays as it is when the name is unknown; otherwise it dials once the
//! interface is up. When several are dialed, one that fails does not keep the others from it, so each has a time of its
//! own. Nothing looks a name up again, although it may belong to a server whose address changes. So the agent dials a
//! peer anew that has had no handshake for `SILENCE`. A working tunnel has one every two minutes. That and the loss of
//! the table are found when the agent looks, within ten minutes. The table is made from the state alone, so it comes
//! back whatever else is wrong. What was taken down or away by hand stays so.
//!
//! Only the side that dials sends keepalives. Without them an idle tunnel could not be told from a broken one. The
//! other side says that it sends none, as older tools keep the last value if the line is missing.
//! The ping of `status` is also what makes a new tunnel shake hands. A server may refuse to answer it, so a handshake
//! within `SILENCE` counts as well. So the loss of a peer shows only when that time is over. wg gives 0 as the time of
//! a handshake that never was.
//!
//! The tunnels go on when the agent is removed. The script that does so leaves our keys and the state in
//! /etc/wireguard/rokan0, and a new agent takes them up before it answers anything: a state that looks empty would have
//! it take the interface down and make a new key. The direct tunnels ended with the old agent, so their peers go. If
//! all of it is here already, only the removal of what was left was interrupted.
//!
//! The private key is handed to wg on its standard input or in a file, never as an argument. `wg show … dump` prints it,
//! so nothing of that output is passed on but the figures of the peers.
//!
//! A key that is lost or damaged is never replaced, as a new one would be another server to every peer. It makes only
//! WireGuard unavailable.
//!
//! shortcut: a table that something else removes, as a restart of nftables.service does with all tables, is back when
//! the agent next looks, within ten minutes. Until then a peer reaches whatever the server's own firewall lets it.

use std::collections::HashSet;
use std::fmt::Write;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rokan_collect::manage::ManageError;
use rokan_collect::network::Network;
use rokan_collect::tunnel::{
    LinkState, ListenFault, PeerStatus, Protocol, Side, Traffic, TunnelKind, TunnelPeer, WireGuardKey, WireGuardOffer, WireGuardOwn, WireGuardSupport,
};
use serde::{Deserialize, Serialize};

use super::{LOOKUP, MARK, Saved, lost, marked, run, save, store, systemctl, vacant};
use crate::manage::packages::WIREGUARD;
use crate::manage::{Manager, Program, checked, exec, file_error, files, firewall};

const INTERFACE: &str = "rokan0";
const UNIT: &str = "wg-quick@rokan0.service";
const KEY: &str = "wireguard";
const QUICK: [&str; 5] = ["Address", "PreUp", "PostDown", "PostUp", "Endpoint"];
const CLEAR: &str = "add table inet rokan0; delete table inet rokan0";
const SILENCE: u64 = 180;
const PING: Duration = Duration::from_secs(1);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Own {
    pub key: Option<WireGuardKey>,
    pub port: u16,
    pub address: Option<Ipv4Addr>,
}

pub(super) fn peers(saved: &Saved) -> impl Iterator<Item = (&TunnelPeer, &WireGuardKey, Ipv4Addr)> {
    saved.peers.iter().filter_map(|peer| match &peer.kind {
        TunnelKind::WireGuard { key, address } => Some((peer, key, *address)),
        TunnelKind::Direct { .. } => None,
    })
}

fn file(manager: &Manager) -> PathBuf {
    manager.etc.join("wireguard/rokan0.conf")
}

fn flags(manager: &Manager) -> Option<u32> {
    let path = manager.proc.with_file_name("sys/class/net").join(INTERFACE).join("flags");
    u32::from_str_radix(fs::read_to_string(path).ok()?.trim().strip_prefix("0x")?, 16).ok()
}

fn up(manager: &Manager) -> bool {
    flags(manager).is_some_and(|flags| flags & 1 != 0)
}

fn known(saved: &Saved) -> Option<&WireGuardKey> {
    saved.wireguard.as_ref()?.key.as_ref()
}

pub(super) fn present(manager: &Manager, until: Instant, saved: &Saved) -> Result<bool, ManageError> {
    let marked = marked(&file(manager))?;
    if flags(manager).is_none() {
        return Ok(marked);
    }
    let shown = run(manager, until, Program::Wg, &["show", INTERFACE, "public-key"]).ok();
    let key = shown.and_then(|shown| WireGuardKey::try_from(String::from_utf8_lossy(&shown.stdout).trim().to_owned()).ok());
    let ours = key.map_or(marked, |key| known(saved) == Some(&key));
    ours.then_some(true).ok_or(ManageError::Conflict)
}

fn support(manager: &Manager, saved: &Saved) -> Result<WireGuardSupport, ManageError> {
    match present(manager, Instant::now() + manager.limits.timeout, saved) {
        Err(ManageError::Conflict) => return Ok(WireGuardSupport::Foreign),
        result => result?,
    };
    Ok(if !kernel(manager) {
        WireGuardSupport::Kernel
    } else if !WIREGUARD.iter().all(|program| program.installed(&manager.limits)) {
        WireGuardSupport::Tools
    } else if secret(manager).map_or(true, |secret| secret.is_none() && known(saved).is_some()) {
        WireGuardSupport::Lost
    } else {
        WireGuardSupport::Ready
    })
}

fn kernel(manager: &Manager) -> bool {
    let release = fs::read_to_string(manager.proc.join("sys/kernel/osrelease")).unwrap_or_default();
    let modules = manager.etc.with_file_name("lib/modules").join(release.trim());
    let lists = |name: &str| fs::read_to_string(modules.join(name)).is_ok_and(|list| list.contains("/wireguard.ko"));
    manager.proc.with_file_name("sys/module/wireguard").exists() || lists("modules.builtin") || lists("modules.dep")
}

fn routes(manager: &Manager) -> Result<Vec<(String, Ipv4Addr, u32)>, ManageError> {
    let address = |text: &str| Some(Ipv4Addr::from(u32::from_str_radix(text, 16).ok()?.to_ne_bytes()));
    let route = |line: &str| {
        let fields: Vec<_> = line.split_ascii_whitespace().collect();
        let mask = address(fields.get(7)?)?;
        Some((fields[0].to_owned(), address(fields[1])?, mask.to_bits().count_ones()))
    };
    let text = fs::read_to_string(manager.proc.join("net/route")).map_err(file_error)?;
    Ok(text.lines().skip(1).filter_map(route).collect())
}

fn networks(manager: &Manager) -> Result<Vec<Network>, ManageError> {
    let near = |(interface, address, prefix): &(String, Ipv4Addr, u32)| interface != INTERFACE && address.octets()[0] == 10 && *prefix >= 12;
    let network = |(_, address, prefix)| format!("{address}/{prefix}").parse().ok();
    Ok(routes(manager)?.into_iter().filter(near).filter_map(network).collect())
}

fn secret(manager: &Manager) -> Result<Option<String>, ManageError> {
    match fs::read_to_string(store(manager, KEY)) {
        Ok(key) if WireGuardKey::try_from(key.clone()).is_ok() => Ok(Some(key)),
        Ok(_) => Err(ManageError::Failed {
            message: "the stored WireGuard key is damaged".into(),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(file_error(error)),
    }
}

fn wg(manager: &Manager, command: &str, input: &str) -> Result<(String, WireGuardKey), ManageError> {
    let output = checked(exec::feed(Program::Wg, &[command], input, &manager.limits)?)?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let key = WireGuardKey::try_from(text.clone()).map_err(|error| ManageError::Failed {
        message: format!("wg {command}: {error}"),
    })?;
    Ok((text, key))
}

pub(super) fn prepare(manager: &Manager, saved: &mut Saved) -> Result<WireGuardOffer, ManageError> {
    let support = support(manager, saved)?;
    let ready = support == WireGuardSupport::Ready;
    let possible = ready || support == WireGuardSupport::Tools;
    if possible && saved.wireguard.is_none() {
        let forwards = firewall::snapshot(manager, None)?.forwards;
        let free = || -> io::Result<u16> {
            loop {
                let port = rokan_tunnel::free_port()?;
                if saved.port != Some(port) {
                    return Ok(port);
                }
            }
        };
        let port = vacant(&forwards, free).map_err(file_error)?;
        saved.wireguard = Some(Own {
            key: None,
            port,
            address: None,
        });
        save(manager, saved)?;
    }
    if ready && let Some(own) = saved.wireguard.as_mut().filter(|own| own.key.is_none()) {
        let secret = match secret(manager)? {
            Some(secret) => secret,
            None => {
                let (secret, _) = wg(manager, "genkey", "")?;
                files::atomic_write(&store(manager, KEY), secret.as_bytes(), None).map_err(file_error)?;
                secret
            }
        };
        own.key = Some(wg(manager, "pubkey", &secret)?.1);
        save(manager, saved)?;
    }
    let own = saved.wireguard.as_ref();
    Ok(WireGuardOffer {
        support,
        port: own.filter(|_| possible).map(|own| own.port),
        key: own.filter(|_| ready).and_then(|own| own.key.clone()),
        address: own.and_then(|own| own.address),
        networks: networks(manager)?,
    })
}

pub(super) fn claim(manager: &Manager, saved: &mut Saved, address: Ipv4Addr) -> Result<Own, ManageError> {
    match prepare(manager, saved)?.support {
        WireGuardSupport::Ready => {}
        WireGuardSupport::Foreign => return Err(ManageError::Conflict),
        WireGuardSupport::Tools | WireGuardSupport::Kernel => return Err(ManageError::UNAVAILABLE),
        WireGuardSupport::Lost => return Err(lost(KEY)),
    }
    let own = saved.wireguard.clone().ok_or(ManageError::UNAVAILABLE)?;
    if own.address.is_some_and(|own| own != address) {
        return Err(ManageError::Invalid);
    }
    Ok(Own { address: Some(address), ..own })
}

pub(super) fn valid(saved: &Saved) -> bool {
    let Some(own) = &saved.wireguard else {
        return peers(saved).next().is_none();
    };
    let mut keys: HashSet<_> = own.key.iter().collect();
    let mut addresses: HashSet<_> = own.address.into_iter().collect();
    let tunnel = |address: Ipv4Addr| address.octets()[0] == 10 && (86..=95).contains(&address.octets()[1]);
    let exit = |side| match side {
        Side::Exit { address: Some(address), .. } => own.address.map(IpAddr::from) == Some(address),
        _ => true,
    };
    own.address.is_none_or(tunnel)
        && peers(saved)
            .all(|(peer, key, address)| tunnel(address) && keys.insert(key) && addresses.insert(address) && peer.rules.iter().all(|rule| exit(rule.side)))
}

pub(super) fn adopt(manager: &Manager) -> Result<(), ManageError> {
    let left = manager.etc.join("wireguard/rokan0");
    if !left.join("state.json").exists() {
        return Ok(());
    }
    if !["state.json", "key", KEY].iter().all(|name| store(manager, name).exists()) {
        let read = |name| files::under_parent(&left.join(name), |path| fs::read(path)).map_err(file_error);
        let mut saved: Saved = serde_json::from_slice(&read("state.json")?).map_err(|error| file_error(error.into()))?;
        saved.peers.retain(|peer| matches!(peer.kind, TunnelKind::WireGuard { .. }));
        saved.revision = (saved.revision + 1).max(crate::now());
        files::private_dir(&manager.directory.join("tunnels"))?;
        for name in ["key", KEY] {
            files::atomic_write(&store(manager, name), &read(name)?, None).map_err(file_error)?;
        }
        save(manager, &saved)?;
    }
    files::under_parent(&left, |path| fs::remove_dir_all(path)).map_err(file_error)
}

fn table(own: Ipv4Addr, saved: &Saved) -> String {
    let mut open = String::new();
    for (peer, _, address) in peers(saved) {
        for rule in &peer.rules {
            let Side::Exit { port, .. } = rule.side else { continue };
            let protocol = match rule.protocol {
                Protocol::Tcp => "tcp",
                Protocol::Udp => "udp",
            };
            let _ = write!(open, "ip saddr {address} {protocol} dport {port} accept; ");
        }
    }
    format!(
        "{CLEAR}; table inet rokan0 {{ \
         chain prerouting {{ type filter hook prerouting priority -150; policy accept; \
         iifname != \"rokan0\" accept; ct direction reply accept; \
         ct state related icmp type {{ destination-unreachable, time-exceeded, parameter-problem }} accept; \
         ip daddr != {own} drop; icmp type echo-request accept; {open}drop; }}; \
         chain forward {{ type filter hook forward priority -10; policy accept; \
         iifname \"rokan0\" tcp flags syn tcp option maxseg size set rt mtu; oifname \"rokan0\" tcp flags syn tcp option maxseg size set rt mtu; }}; }}"
    )
}

fn content(port: u16, address: Ipv4Addr, secret: &str, saved: &Saved, table: &str) -> String {
    let mut text =
        format!("{MARK}\n[Interface]\nPrivateKey = {secret}\nAddress = {address}/32\nListenPort = {port}\nPreUp = nft '{table}'\nPostDown = nft '{CLEAR}'\n");
    let mut sections = String::new();
    for (peer, key, address) in peers(saved) {
        let key = String::from(key.clone());
        let _ = write!(sections, "[Peer]\nPublicKey = {key}\nAllowedIPs = {address}/32\n");
        match &peer.dial {
            Some(dial) if dial.parse::<SocketAddr>().is_ok() => {
                let _ = writeln!(sections, "Endpoint = {dial}");
            }
            Some(dial) => {
                let _ = writeln!(
                    text,
                    "PostUp = WG_ENDPOINT_RESOLUTION_RETRIES=2 timeout 5 wg set {INTERFACE} peer {key} endpoint {dial} || true"
                );
            }
            None => {}
        }
        let _ = writeln!(sections, "PersistentKeepalive = {}", if peer.dial.is_some() { 25 } else { 0 });
    }
    text + &sections
}

pub(super) fn place(manager: &Manager, until: Instant, saved: &Saved, new: impl Fn(&TunnelPeer) -> bool) -> Result<(), ManageError> {
    let present = present(manager, until, saved);
    if peers(saved).next().is_none() {
        return match present {
            Ok(true) => remove(manager, until),
            Ok(false) | Err(ManageError::Conflict) => Ok(()),
            Err(error) => Err(error),
        };
    }
    present?;
    let own = saved.wireguard.as_ref().ok_or(ManageError::Invalid)?;
    let address = own.address.ok_or(ManageError::Invalid)?;
    let secret = secret(manager)?.ok_or_else(|| lost(KEY))?;
    let table = table(address, saved);
    let content = content(own.port, address, &secret, saved, &table);
    files::write_mode(&file(manager), content.as_bytes(), 0o600, None).map_err(file_error)?;
    systemctl(manager, until, &["enable", UNIT])?;
    if !up(manager) {
        delete(manager, until)?;
        systemctl(manager, until, &["restart", UNIT]).map_err(|error| match !up(manager) && rokan_tunnel::taken(own.port) {
            true => ManageError::Listen {
                port: own.port,
                fault: ListenFault::PortInUse,
            },
            false => error,
        })?;
        return dial(manager, saved, |peer, _| new(peer));
    }
    dial(manager, saved, |peer, _| new(peer))?;
    sync(manager, until, &content)?;
    let there: HashSet<_> = routes(manager)?
        .into_iter()
        .filter_map(|(interface, address, prefix)| (interface == INTERFACE && prefix == 32).then_some(address))
        .collect();
    let wanted: HashSet<_> = peers(saved).map(|(.., address)| address).collect();
    let route = |action, address| {
        let to = format!("{address}/32");
        checked(run(manager, until, Program::Ip, &["-4", "route", action, &to, "dev", INTERFACE])?).map(drop)
    };
    wanted.difference(&there).try_for_each(|address| route("add", address))?;
    there.difference(&wanted).try_for_each(|address| route("del", address))?;
    checked(run(manager, until, Program::Nft, &[&table])?).map(drop)
}

pub(super) fn dial(manager: &Manager, saved: &Saved, wanted: impl Fn(&TunnelPeer, &WireGuardKey) -> bool) -> Result<(), ManageError> {
    let mut result = Ok(());
    for (peer, key, _) in peers(saved).filter(|(peer, key, _)| wanted(peer, key)) {
        let Some(dial) = &peer.dial else { continue };
        let args = ["set", INTERFACE, "peer", &String::from(key.clone()), "endpoint", dial];
        result = result.and(run(manager, Instant::now() + LOOKUP, Program::Wg, &args).and_then(checked).map(drop));
    }
    result
}

pub(super) fn tend(manager: &Manager, saved: &Saved) -> Result<(), ManageError> {
    if peers(saved).next().is_none() || !up(manager) {
        return Ok(());
    }
    let until = Instant::now() + manager.limits.timeout;
    present(manager, until, saved)?;
    let own = saved.wireguard.as_ref().and_then(|own| own.address).ok_or(ManageError::Invalid)?;
    let nft = |args: &[&str]| run(manager, until, Program::Nft, args).and_then(checked);
    let restored = nft(&["list", "table", "inet", INTERFACE]).or_else(|_| nft(&[&table(own, saved)]));
    let dialed = dump(manager, until).and_then(|dump| dial(manager, saved, |_, key| figures(&dump, key).is_some_and(|[handshake, ..]| silent(handshake))));
    restored.and(dialed)
}

fn sync(manager: &Manager, until: Instant, content: &str) -> Result<(), ManageError> {
    let path = file(manager).with_extension("sync");
    let plain = content.lines().filter(|line| !QUICK.iter().any(|name| line.starts_with(name)));
    let plain: String = plain.flat_map(|line| [line, "\n"]).collect();
    files::write_mode(&path, plain.as_bytes(), 0o600, None).map_err(file_error)?;
    let synced = run(manager, until, Program::Wg, &["syncconf", INTERFACE, &path.to_string_lossy()]).and_then(checked);
    fs::remove_file(&path).map_err(file_error)?;
    synced.map(drop)
}

fn delete(manager: &Manager, until: Instant) -> Result<(), ManageError> {
    if flags(manager).is_some() {
        checked(run(manager, until, Program::Ip, &["link", "delete", "dev", INTERFACE])?)?;
    }
    Ok(())
}

fn remove(manager: &Manager, until: Instant) -> Result<(), ManageError> {
    systemctl(manager, until, &["disable", "--now", UNIT])?;
    run(manager, until, Program::Systemctl, &["reset-failed", UNIT])?;
    delete(manager, until)?;
    checked(run(manager, until, Program::Nft, &[CLEAR])?)?;
    match files::under_parent(&file(manager), |path| fs::remove_file(path).and_then(|()| files::sync_parent(path))) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(file_error(error)),
        _ => Ok(()),
    }
}

pub(super) fn own(manager: &Manager, saved: &Saved) -> Option<WireGuardOwn> {
    let own = saved.wireguard.as_ref()?;
    Some(WireGuardOwn {
        key: own.key.clone()?,
        address: own.address?,
        port: own.port,
        up: up(manager) && marked(&file(manager)) == Ok(true),
    })
}

fn dump(manager: &Manager, until: Instant) -> Result<String, ManageError> {
    let output = checked(run(manager, until, Program::Wg, &["show", INTERFACE, "dump"])?)?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn figures(dump: &str, key: &WireGuardKey) -> Option<[u64; 3]> {
    let key = String::from(key.clone());
    let line = dump.lines().skip(1).find_map(|line| line.strip_prefix(&key))?;
    let mut figures = line.split('\t').skip(4).map_while(|field| field.parse().ok());
    Some([figures.next()?, figures.next()?, figures.next()?])
}

fn silent(handshake: u64) -> bool {
    handshake + SILENCE < crate::now()
}

pub(super) fn status(manager: &Manager, saved: &Saved) -> Vec<PeerStatus> {
    if peers(saved).next().is_none() || !up(manager) {
        return Vec::new();
    }
    let until = Instant::now() + manager.limits.timeout;
    let Ok(dump) = dump(manager, until) else { return Vec::new() };
    let addresses: Vec<_> = peers(saved).map(|(.., address)| address.into()).collect();
    let mut delays = (manager.ping)(&addresses, PING).into_iter();
    let status = |(peer, key, _): (&TunnelPeer, &WireGuardKey, _)| {
        let delay = delays.next()?;
        let [handshake, received, sent] = figures(&dump, key)?;
        Some(PeerStatus {
            key: peer.key.clone(),
            link: match (delay, handshake) {
                (None, 0) => LinkState::Connecting,
                (None, _) if silent(handshake) => LinkState::Unreachable,
                _ => LinkState::Up,
            },
            down: None,
            handshake: (handshake != 0).then_some(handshake),
            rtt: delay.map(|delay| delay.as_micros() as u32),
            rules: Vec::new(),
            traffic: Some(Traffic { received, sent }),
        })
    };
    peers(saved).filter_map(status).collect()
}
