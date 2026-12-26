//! The tunnels to other servers. The truth is `tunnels/state.json` in the agent's data directory, with the key of the
//! direct tunnels in `tunnels/key`, which is also the name of this server in both kinds, and that of WireGuard in
//! `tunnels/wireguard`. What follows is about the direct tunnels; `wireguard` does the same for the others. Both have
//! the revision, the lock and the rollback in common. A change touches only the kind of its tunnel, so that a failure of
//! the other does not hold it up. Only the start of the agent puts both into place.
//!
//! The tunnel process, `rokan-agent tunnel` in a systemd unit of its own, faces the internet as an
//! unprivileged dynamic user and gets nothing but a copy: `config.json` and `key` in its state directory. A change
//! brings the unit and the copy into place, starts or reloads the process and takes effect in the state only after the
//! process has accepted it; otherwise the old state is put back into place in the same way.
//!
//! A revision is one more than the last or the clock in seconds, whichever is larger. So the revisions of a new
//! installation do not begin again at those of an earlier one, and a computer that still holds the old state is refused.
//!
//! The process outlives the agent, so neither an agent restart nor an update touches a connection. At its start the
//! agent puts its state into place once more, which repairs what is missing or different, and it does so again every ten
//! minutes after an attempt or a rollback that failed (`Manager::tunnel_write` holds whether the state is in place).
//! After an update the old process goes on until it has no connection, and is restarted then. To find that out only the
//! version and the connections are read from its answer, so a changed status cannot keep an old process alive. An old
//! process may also refuse what the agent puts into place, which does not prevent its restart either. A foreign unit
//! does.
//!
//! Every change reserves the data directory as the other modules do, so an upgrade, an uninstall and a change never
//! meet; whoever comes second is told `Busy`. The look at the process then comes again after ten seconds: at the start
//! of the agent the directory is often held by the script that updates the agent, which is soon done.
//!
//! With DynamicUser systemd keeps the state directory below /var/lib/private and makes /var/lib/rokan-tunnel a link to
//! it. The copy is written to the real place by rename and never read back, because it belongs to the process. Files
//! get the owner of the directory: systemd corrects owners only when that of the directory itself is wrong.
//! systemd leaves the copy where it is when the unit goes, so the last peer takes it along. That happens before the
//! unit file goes: the unit is what says that the directory is ours, and an interrupted cleanup is finished at the next
//! start. Without our unit nothing is removed. A file without our mark at its place is a conflict and stays, and of the
//! names in /var/lib only the directory and the link to it go. systemd cannot stop a unit that it does not know any
//! more, which is fine if it says clearly that nothing runs.
//! systemd before 240 does not tell a service its runtime directory, so the unit does. A process that has just been
//! started needs a moment before it listens, so a reload is tried again for a while.
//!
//! Two owners of one port would hide each other: a firewall redirect takes the packets before any socket sees them. So
//! an entry is refused where a forward exists, and the firewall module asks `holds` before it adds one. Only entries
//! that are new are compared, so that a firewall that cannot be read does not stand in the way of any other change.
//! The tunnel's own port and that of WireGuard are two more that `holds` knows. They are chosen once and for good, so
//! that needs a firewall that can be read. A WireGuard entry is the reverse: a forward on its port is what makes it work.
//!
//! The private key stays as well: a new one would be another server to every peer, so one that is lost is never
//! replaced.
//!
//! A change has the time of its request for everything it runs and waits for, and a rollback the same time once more.
//!
//! What the process answers is bounded by `rokan_tunnel::ask` and shown, never acted on, apart from its version.
//!
//! The source address towards a peer comes from connecting a UDP socket, which asks for the route and sends nothing.
//!
//! shortcut: an exit address counts as one of this host when a socket can be bound to it, which is true for every
//! address where ip_nonlocal_bind is set. Compare with the interfaces if exits must be confined there.

mod wireguard;

use std::collections::HashSet;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs, UdpSocket};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use rokan_collect::manage::{Forward, ManageError, ManageReply, ManageRequest, RuleProtocol};
use rokan_collect::tunnel::{
    Config, Peer, Protocol, PublicKey, Rule, Side, Status, Tunnel, TunnelKind, TunnelOffer, TunnelPeer, TunnelRule, TunnelService, TunnelState,
};
use serde::{Deserialize, Serialize};

use super::sites::apply::{Reservation, reservation};
use super::{Manager, Operation, Program, Reply, checked, exec, file_error, files, firewall};

const UNIT: &str = "rokan-tunnel.service";
const MARK: &str = "# rokan-agent managed";
const PEERS: usize = 64;
const RULES: usize = 256;
const TEXT: usize = 128;
const SERVICE: usize = 64;
const NAME: usize = 255;
const LOOKUP: Duration = Duration::from_secs(5);
const START: Duration = Duration::from_secs(10);
const ANSWER: Duration = Duration::from_secs(2);
const PAUSE: Duration = Duration::from_millis(100);
const TRIES: usize = 100;
const CONTENT: &str = "# rokan-agent managed
[Unit]
Description=Rokan tunnel
After=network.target
StartLimitIntervalSec=0
[Service]
ExecStart=/opt/rokan-agent/bin/rokan-agent tunnel /var/lib/rokan-tunnel
DynamicUser=yes
StateDirectory=rokan-tunnel
StateDirectoryMode=0700
RuntimeDirectory=rokan-tunnel
Environment=RUNTIME_DIRECTORY=/run/rokan-tunnel
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
ProtectHome=yes
PrivateDevices=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
LimitNOFILE=524288
Restart=always
RestartSec=1
[Install]
WantedBy=multi-user.target
";

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    revision: u64,
    port: Option<u16>,
    peers: Vec<TunnelPeer>,
    wireguard: Option<wireguard::Own>,
}

pub(super) fn dispatch(op: &Operation<'_>, request: ManageRequest) -> Reply {
    let manager = op.manager;
    if !available(manager) {
        return Err(ManageError::UNAVAILABLE);
    }
    if let ManageRequest::TunnelPrepare { peer: Some(peer) } = &request
        && !rokan_tunnel::is_host(peer)
    {
        return Err(ManageError::Invalid);
    }
    if let ManageRequest::TunnelList = request {
        let saved = load(manager)?;
        let status = status(manager, &saved);
        let data = state(manager, saved, status)?;
        return ManageReply::Data { data, truncated: false }.encode();
    }
    let (reservation, mut placed) = lock(manager)?;
    let mut saved = load(manager)?;
    let state = match request {
        ManageRequest::TunnelPrepare { peer } => {
            let (key, port) = prepare(manager, &mut saved)?;
            let wireguard = wireguard::prepare(manager, &mut saved)?;
            drop((reservation, placed));
            let (resolved, egress) = reached(&peer.and_then(resolve).unwrap_or_default(), egress);
            let data = TunnelOffer {
                key,
                port,
                resolved,
                egress,
                wireguard,
            };
            return ManageReply::Data { data, truncated: false }.encode();
        }
        ManageRequest::TunnelApply { revision, .. } | ManageRequest::TunnelRemove { revision, .. } if revision != saved.revision => {
            return Err(ManageError::Conflict);
        }
        ManageRequest::TunnelApply { peer, address, .. } => {
            let own = prepare(manager, &mut saved)?;
            let wireguard = match (&peer.kind, address) {
                (TunnelKind::Direct { .. }, None) => saved.wireguard.clone(),
                (TunnelKind::WireGuard { .. }, Some(address)) => Some(wireguard::claim(manager, &mut saved, address)?),
                _ => return Err(ManageError::Invalid),
            };
            let key = peer.key.clone();
            let mut next = Saved { wireguard, ..saved.clone() };
            match next.peers.iter_mut().find(|old| old.key == peer.key) {
                Some(old) => *old = peer,
                None => next.peers.push(peer),
            }
            valid(&next, &own).ok_or(ManageError::Invalid)?;
            forwarded(manager, &saved, &next)?;
            change(op, &mut placed, &saved, next, &key)?
        }
        ManageRequest::TunnelRemove { key, rule, .. } => {
            let mut next = saved.clone();
            let index = next.peers.iter().position(|peer| peer.key == key).ok_or(ManageError::NotFound)?;
            match rule {
                None => drop(next.peers.remove(index)),
                Some(id) => {
                    let rules = &mut next.peers[index].rules;
                    rules.remove(rules.iter().position(|rule| rule.id == id).ok_or(ManageError::NotFound)?);
                }
            }
            change(op, &mut placed, &saved, next, &key)?
        }
        _ => return Err(ManageError::Invalid),
    };
    ManageReply::Data { data: state, truncated: false }.encode()
}

fn lock(manager: &Manager) -> Result<(Reservation, MutexGuard<'_, bool>), ManageError> {
    let guard = manager.tunnel_write.try_lock().map_err(|_| ManageError::Busy)?;
    manager.limits.check()?;
    let reservation = reservation(manager)?;
    wireguard::adopt(manager)?;
    Ok((reservation, guard))
}

#[cfg(target_os = "linux")]
pub(crate) fn start(manager: &Manager) -> io::Result<()> {
    if available(manager) {
        report("state of the earlier agent", wireguard::adopt(manager));
    }
    let manager = manager.clone();
    thread::Builder::new().spawn(move || {
        if !available(&manager) {
            return;
        }
        while manager.limits.check().is_ok() {
            thread::sleep(check(&manager));
        }
    })?;
    Ok(())
}

#[cfg(any(test, target_os = "linux"))]
pub(super) fn check(manager: &Manager) -> Duration {
    match tend(manager) {
        Err(ManageError::Busy) => Duration::from_secs(10),
        result => {
            report("check", result);
            Duration::from_secs(600)
        }
    }
}

pub(super) fn tend(manager: &Manager) -> Result<(), ManageError> {
    let (_reservation, mut placed) = lock(manager)?;
    let saved = load(manager)?;
    let until = Instant::now() + manager.limits.timeout;
    let mut restored = Ok(());
    if !*placed {
        restored = place(manager, until, &saved).map(drop).and(wireguard::place(manager, until, &saved, |_| false));
        *placed = restored.is_ok();
    }
    let restored = restored.and(wireguard::tend(manager, &saved));
    if direct(&saved).next().is_none() {
        return restored;
    }
    restored.and(renew(manager))
}

#[derive(Deserialize)]
struct Running {
    version: String,
    peers: Vec<RunningPeer>,
}

#[derive(Deserialize)]
struct RunningPeer {
    rules: Vec<RunningRule>,
}

#[derive(Deserialize)]
struct RunningRule {
    active: u32,
}

fn renew(manager: &Manager) -> Result<(), ManageError> {
    let status: Running = rokan_tunnel::ask(&socket(manager), "status", ANSWER).map_err(file_error)?;
    let idle = status.peers.iter().flat_map(|peer| &peer.rules).all(|rule| rule.active == 0);
    if status.version != crate::VERSION && idle && managed(manager)? {
        systemctl(manager, Instant::now() + manager.limits.timeout, &["restart", UNIT])?;
    }
    Ok(())
}

fn report(what: &str, result: Result<(), ManageError>) {
    if let Err(error) = result {
        crate::log(format_args!("rokan-agent: tunnel {what}: {error:?}"));
    }
}

fn available(manager: &Manager) -> bool {
    manager.proc.with_file_name("run/systemd/system").is_dir()
}

fn unit(manager: &Manager) -> PathBuf {
    manager.etc.join("systemd/system").join(UNIT)
}

fn socket(manager: &Manager) -> PathBuf {
    manager.proc.with_file_name("run/rokan-tunnel/control.sock")
}

fn store(manager: &Manager, name: &str) -> PathBuf {
    manager.directory.join("tunnels").join(name)
}

fn load(manager: &Manager) -> Result<Saved, ManageError> {
    match fs::read(store(manager, "state.json")) {
        Ok(content) => serde_json::from_slice(&content).map_err(|error| file_error(error.into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(error) => Err(file_error(error)),
    }
}

fn save(manager: &Manager, saved: &Saved) -> Result<(), ManageError> {
    let content = serde_json::to_vec(saved).map_err(|error| file_error(error.into()))?;
    files::atomic_write(&store(manager, "state.json"), &content, None).map_err(file_error)
}

fn identity(manager: &Manager) -> Result<Option<(Vec<u8>, PublicKey)>, ManageError> {
    match fs::read(store(manager, "key")) {
        Ok(document) => {
            let key = rokan_tunnel::public(&document).ok_or_else(|| ManageError::Failed {
                message: "the stored tunnel key is damaged".into(),
            })?;
            Ok(Some((document, key)))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(file_error(error)),
    }
}

fn lost(name: &str) -> ManageError {
    ManageError::Failed {
        message: format!("the tunnel key of this server is missing or damaged: put data/tunnels/{name} back, or remove data/tunnels to begin anew"),
    }
}

fn prepare(manager: &Manager, saved: &mut Saved) -> Result<(PublicKey, u16), ManageError> {
    files::private_dir(&manager.directory.join("tunnels"))?;
    let key = match identity(manager)? {
        Some((_, key)) => key,
        None if saved.port.is_some() => return Err(lost("key")),
        None => {
            let (document, key) = rokan_tunnel::generate();
            files::atomic_write(&store(manager, "key"), &document, None).map_err(file_error)?;
            key
        }
    };
    let port = match saved.port {
        Some(port) => port,
        None => {
            let forwards = firewall::snapshot(manager, None)?.forwards;
            let port = vacant(&forwards, rokan_tunnel::free_port).map_err(file_error)?;
            saved.port = Some(port);
            save(manager, saved)?;
            port
        }
    };
    Ok((key, port))
}

pub(super) fn vacant(forwards: &[Forward], mut free: impl FnMut() -> io::Result<u16>) -> io::Result<u16> {
    for _ in 0..TRIES {
        let port = free()?;
        if forwards.iter().all(|forward| forward.port != port) {
            return Ok(port);
        }
    }
    Err(io::Error::other("every port tried is redirected by the firewall"))
}

fn resolve(host: String) -> Option<Vec<IpAddr>> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .spawn(move || sender.send((host, 0).to_socket_addrs().ok()?.map(|address| address.ip()).collect()).ok())
        .ok()?;
    receiver.recv_timeout(LOOKUP).ok()
}

pub(super) fn reached(found: &[IpAddr], egress: impl Fn(IpAddr) -> Option<IpAddr>) -> (Option<IpAddr>, Option<IpAddr>) {
    let routed = found.iter().find_map(|address| Some((*address, egress(*address)?)));
    routed.map_or((found.first().copied(), None), |(address, source)| (Some(address), Some(source)))
}

fn egress(address: IpAddr) -> Option<IpAddr> {
    let any: IpAddr = if address.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    socket.connect((address, 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

fn direct(saved: &Saved) -> impl Iterator<Item = &TunnelPeer> {
    saved.peers.iter().filter(|peer| matches!(peer.kind, TunnelKind::Direct { .. }))
}

fn entries(saved: &Saved) -> impl Iterator<Item = (RuleProtocol, u16)> {
    direct(saved).flat_map(|peer| &peer.rules).filter_map(|rule| {
        let protocol = match rule.protocol {
            Protocol::Tcp => RuleProtocol::Tcp,
            Protocol::Udp => RuleProtocol::Udp,
        };
        match rule.side {
            Side::Entry { port, .. } => Some((protocol, port)),
            Side::Exit { .. } => None,
        }
    })
}

pub(super) fn holds(manager: &Manager, protocol: RuleProtocol, port: u16) -> Result<bool, ManageError> {
    let saved = load(manager)?;
    let wireguard = saved.wireguard.as_ref().map(|own| own.port);
    Ok([saved.port, wireguard].contains(&Some(port)) || entries(&saved).any(|entry| entry == (protocol, port)))
}

fn forwarded(manager: &Manager, old: &Saved, next: &Saved) -> Result<(), ManageError> {
    let new: Vec<_> = entries(next).filter(|entry| !entries(old).any(|held| held == *entry)).collect();
    if !new.is_empty() {
        let state = firewall::snapshot(manager, None)?;
        if state.forwards.iter().any(|forward| new.contains(&(forward.protocol, forward.port))) {
            return Err(ManageError::Conflict);
        }
    }
    Ok(())
}

fn config<'a>(listen: Option<u16>, peers: impl Iterator<Item = &'a TunnelPeer>) -> Config {
    let rule = |rule: &TunnelRule| Rule {
        id: rule.id,
        protocol: rule.protocol,
        side: rule.side,
    };
    let peer = |peer: &TunnelPeer| Peer {
        key: peer.key.clone(),
        dial: peer.dial.clone(),
        transport: peer.transport(),
        rules: peer.rules.iter().map(rule).collect(),
    };
    Config {
        listen,
        peers: peers.map(peer).collect(),
    }
}

fn valid(saved: &Saved, own: &(PublicKey, u16)) -> Option<()> {
    let short = |text: &str, most: usize| text.chars().count() <= most && !text.contains(char::is_control);
    let text = |text: &str| short(text, TEXT);
    let service = |service: &TunnelService| {
        service.port != 0 && service.name.as_deref().is_none_or(|name| short(name, SERVICE)) && service.unit.as_deref().is_none_or(|unit| short(unit, NAME))
    };
    let rules = || saved.peers.iter().flat_map(|peer| &peer.rules);
    let wireguard = saved.wireguard.as_ref().map(|own| own.port);
    let mut entries = HashSet::new();
    let fits = saved.peers.len() <= PEERS
        && rules().count() <= RULES
        && saved
            .peers
            .iter()
            .all(|peer| peer.key != own.0 && text(&peer.name) && peer.host.as_deref().is_none_or(text))
        && rules().all(|rule| rule.service.as_ref().is_none_or(service))
        && rules().all(|rule| match rule.side {
            Side::Entry { port, .. } => port != own.1 && wireguard != Some(port) && entries.insert((rule.protocol, port)),
            Side::Exit { .. } => true,
        })
        && direct(saved).flat_map(|peer| &peer.rules).all(|rule| match rule.side {
            Side::Exit { address: Some(address), .. } => {
                let address = address.to_canonical();
                !address.is_unspecified() && !address.is_multicast() && UdpSocket::bind((address, 0)).is_ok()
            }
            _ => true,
        })
        && wireguard::valid(saved);
    (fits && rokan_tunnel::check(&config(saved.port, saved.peers.iter())).is_ok()).then_some(())
}

fn change(op: &Operation<'_>, placed: &mut bool, old: &Saved, mut next: Saved, key: &PublicKey) -> Result<TunnelState, ManageError> {
    let manager = op.manager;
    let changed = |peer: &TunnelPeer| peer.key == *key;
    let ours = wireguard::peers(old).any(|(peer, ..)| changed(peer));
    if ours {
        wireguard::present(manager, op.deadline, old)?;
    }
    let wireguard = ours || wireguard::peers(&next).any(|(peer, ..)| changed(peer));
    let process = direct(old).chain(direct(&next)).any(changed);
    if process && direct(&next).next().is_none() && !managed(manager)? {
        stop(manager, op.deadline)?;
    }
    let place = |until, saved: &Saved, dials: bool| {
        let status = if process { place(manager, until, saved)? } else { None };
        if wireguard {
            wireguard::place(manager, until, saved, |peer| dials && changed(peer))?;
        }
        Ok(status)
    };
    next.revision = (next.revision + 1).max(crate::now());
    let result = place(op.deadline, &next, true).and_then(|placed| save(manager, &next).map(|()| placed));
    match result {
        Ok(placed) => {
            let status = placed.or_else(|| status(manager, &next));
            state(manager, next, status)
        }
        Err(error) => {
            let undone = place(Instant::now() + manager.limits.timeout, old, false).and_then(|_| wireguard::dial(manager, old, |peer, _| changed(peer)));
            *placed &= undone.is_ok();
            report("rollback", undone);
            Err(error)
        }
    }
}

fn stop(manager: &Manager, until: Instant) -> Result<(), ManageError> {
    let Err(error) = systemctl(manager, until, &["stop", UNIT]) else {
        return Ok(());
    };
    match run(manager, until, Program::Systemctl, &["is-active", UNIT])?.stdout.trim_ascii() {
        b"inactive" | b"failed" | b"unknown" => Ok(()),
        _ => Err(error),
    }
}

fn managed(manager: &Manager) -> Result<bool, ManageError> {
    marked(&unit(manager))
}

fn marked(path: &Path) -> Result<bool, ManageError> {
    match path.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(file_error(error)),
        Ok(meta) if meta.is_file() && fs::read_to_string(path).is_ok_and(|content| content.lines().next() == Some(MARK)) => Ok(true),
        Ok(_) => Err(ManageError::Conflict),
    }
}

fn status(manager: &Manager, saved: &Saved) -> Option<Status> {
    direct(saved).next()?;
    rokan_tunnel::ask(&socket(manager), "status", ANSWER).ok()
}

fn place(manager: &Manager, until: Instant, saved: &Saved) -> Result<Option<Status>, ManageError> {
    let present = managed(manager)?;
    let path = unit(manager);
    if direct(saved).next().is_none() {
        if present {
            systemctl(manager, until, &["disable", "--now", UNIT])?;
            clear(manager).map_err(file_error)?;
            fs::remove_file(&path).and_then(|()| files::sync_parent(&path)).map_err(file_error)?;
            systemctl(manager, until, &["daemon-reload"])?;
        }
        return Ok(None);
    }
    if !present || fs::read(&path).map_err(file_error)? != CONTENT.as_bytes() {
        files::publish(&path, CONTENT.as_bytes(), 0o644, None, false)
            .and_then(|_| files::sync_parent(&path))
            .map_err(file_error)?;
        systemctl(manager, until, &["daemon-reload"])?;
    }
    copy(manager, saved)?;
    systemctl(manager, until, &["enable", "--now", UNIT])?;
    reload(manager, until).map(Some)
}

fn clear(manager: &Manager) -> io::Result<()> {
    let remove = |name, operation: fn(&Path) -> io::Result<()>| match files::under_parent(&manager.etc.with_file_name(name), operation) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    };
    remove("var/lib/private/rokan-tunnel", |path| {
        if path.symlink_metadata()?.is_dir() {
            fs::remove_dir_all(path)
        } else {
            Ok(())
        }
    })?;
    remove("var/lib/rokan-tunnel", |path| {
        let ours = fs::read_link(path).is_ok_and(|to| Path::new("/var/lib").join(to) == Path::new("/var/lib/private/rokan-tunnel"));
        if ours { fs::remove_file(path) } else { Ok(()) }
    })
}

fn copy(manager: &Manager, saved: &Saved) -> Result<(), ManageError> {
    let (document, _) = identity(manager)?.ok_or_else(|| lost("key"))?;
    let content = serde_json::to_vec(&config(saved.port, direct(saved))).map_err(|error| file_error(error.into()))?;
    let private = manager.etc.with_file_name("var/lib/private");
    let directory = private.join("rokan-tunnel");
    files::private_dir(&private)?;
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&directory)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(file_error(error));
    }
    let meta = directory.symlink_metadata().map_err(file_error)?;
    if !meta.is_dir() {
        return Err(file_error(io::ErrorKind::NotADirectory.into()));
    }
    for (name, content) in [("key", document), ("config.json", content)] {
        files::publish(&directory.join(name), &content, 0o600, Some((meta.uid(), meta.gid())), false).map_err(file_error)?;
    }
    files::sync_parent(&directory.join("key")).map_err(file_error)
}

fn reload(manager: &Manager, until: Instant) -> Result<Status, ManageError> {
    let deadline = until.min(Instant::now() + START);
    loop {
        match rokan_tunnel::ask(&socket(manager), "reload", crate::remaining(deadline).ok_or(ManageError::Timeout)?) {
            Ok(status) => return Ok(status),
            Err(error) if error.kind() == io::ErrorKind::Other || Instant::now() + PAUSE > deadline => {
                return Err(ManageError::Failed {
                    message: format!("rokan-tunnel: {error}"),
                });
            }
            Err(_) => thread::sleep(PAUSE),
        }
    }
}

fn run(manager: &Manager, until: Instant, program: Program, args: &[&str]) -> Result<exec::Output, ManageError> {
    let limits = exec::Limits {
        timeout: crate::remaining(until).ok_or(ManageError::Timeout)?,
        ..manager.limits.clone()
    };
    let args: Vec<_> = args.iter().map(AsRef::as_ref).collect();
    exec::run(program, &args, limits)
}

fn systemctl(manager: &Manager, until: Instant, args: &[&str]) -> Result<(), ManageError> {
    checked(run(manager, until, Program::Systemctl, args)?).map(drop)
}

fn state(manager: &Manager, saved: Saved, status: Option<Status>) -> Result<TunnelState, ManageError> {
    let (listen, mut peers) = status.map(|status| (status.listen, status.peers)).unwrap_or_default();
    peers.extend(wireguard::status(manager, &saved));
    let tunnel = |peer: TunnelPeer| Tunnel {
        status: peers.iter().find(|status| status.key == peer.key).cloned(),
        peer,
    };
    Ok(TunnelState {
        revision: saved.revision,
        now: crate::now(),
        key: identity(manager)?.map(|(_, key)| key),
        port: saved.port,
        listen,
        wireguard: wireguard::own(manager, &saved),
        tunnels: saved.peers.into_iter().map(tunnel).collect(),
    })
}
