//! ss -H -ltnup puts the local endpoint in column five for both TCP and UDP. An address can carry its interface
//! ("127.0.0.53%lo", "[fe80::1]%eth0"), and "*", 0.0.0.0 and [::] all stand for every address.
//! A dual-stack socket or several workers may repeat a process name.
//! A system service is a process whose cgroup lies below nothing but slices. What runs in a container has the scope or
//! the directory of the container above it, and what a user's own systemd runs is below user.slice.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::IpAddr;
use std::time::Instant;

use rokan_collect::manage::{Listener, RuleProtocol};

use super::{FirewallEntry, ManageError, Manager, Program, Reader, protocol};

const ARGS: [&str; 2] = ["-H", "-ltnup"];

struct Socket<'a> {
    protocol: RuleProtocol,
    address: Option<IpAddr>,
    port: u16,
    processes: Vec<(&'a str, &'a str)>,
}

fn process(text: &str) -> Option<(&str, &str)> {
    let (name, rest) = text.split_once("\",pid=")?;
    Some((name, rest.split(',').next()?))
}

fn sockets(text: &str) -> impl Iterator<Item = Socket<'_>> {
    text.lines().filter_map(|line| {
        let mut fields = line.split_ascii_whitespace();
        let protocol = fields.next().and_then(protocol)?;
        let (address, port) = fields.nth(3)?.rsplit_once(':')?;
        let address = match address.split('%').next()? {
            "*" => None,
            address => {
                let address = address.trim_matches(['[', ']']).parse::<IpAddr>().ok()?;
                Some(address.to_canonical()).filter(|address| !address.is_unspecified())
            }
        };
        Some(Socket {
            protocol,
            address,
            port: port.parse().ok()?,
            processes: line.split("(\"").skip(1).filter_map(process).collect(),
        })
    })
}

pub(super) fn mark(reader: &Reader<'_>, entries: &mut [FirewallEntry]) -> Result<(), ManageError> {
    let text = match reader.text(Program::Ss, &ARGS) {
        Ok(text) => text,
        Err(ManageError::Unavailable { .. } | ManageError::Failed { .. }) => return reader.manager.limits.check(),
        Err(error) => return Err(error),
    };
    let mut ports = BTreeMap::<u16, Vec<_>>::new();
    for socket in sockets(&text) {
        let names = socket.processes.iter().map(|(name, _)| (socket.protocol, *name));
        ports.entry(socket.port).or_default().extend(names);
    }
    for entry in entries {
        let FirewallEntry::Rule { rule, listener, .. } = entry else { continue };
        if rule.direction == rokan_collect::manage::Direction::Out {
            continue;
        }
        let names = rule
            .ports
            .iter()
            .flat_map(|port| ports.range(port.from..=port.to))
            .flat_map(|(_, processes)| processes)
            .filter(|(proto, _)| rule.protocol.is_none_or(|p| p == *proto))
            .map(|(_, name)| *name)
            .collect::<BTreeSet<_>>();
        *listener = joined(names);
    }
    Ok(())
}

fn joined(names: BTreeSet<&str>) -> Option<String> {
    (!names.is_empty()).then(|| names.into_iter().collect::<Vec<_>>().join(", "))
}

pub(in crate::manage) fn list(manager: &Manager) -> Result<Vec<Listener>, ManageError> {
    let reader = Reader {
        manager,
        deadline: Instant::now() + manager.limits.timeout,
    };
    let text = reader.text(Program::Ss, &ARGS)?;
    let mut rows = BTreeMap::<_, BTreeSet<_>>::new();
    for socket in sockets(&text) {
        let key = (socket.port, socket.protocol == RuleProtocol::Udp, socket.address);
        rows.entry(key).or_default().extend(socket.processes);
    }
    let row = |((port, udp, address), processes): (_, BTreeSet<(&str, &str)>)| Listener {
        protocol: if udp { RuleProtocol::Udp } else { RuleProtocol::Tcp },
        address,
        port,
        unit: processes.iter().find_map(|(_, pid)| unit(manager, pid)),
        process: joined(processes.into_iter().map(|(name, _)| name).collect()),
    };
    Ok(rows.into_iter().map(row).collect())
}

fn unit(manager: &Manager, pid: &str) -> Option<String> {
    let pid: u32 = pid.parse().ok()?;
    let groups = fs::read_to_string(manager.proc.join(format!("{pid}/cgroup"))).ok()?;
    groups.lines().find_map(|line| {
        let path = line.splitn(3, ':').nth(2)?.strip_prefix('/')?;
        let name = path.split('/').find(|part| !part.ends_with(".slice"))?;
        (name.ends_with(".service") && !path.starts_with("user.slice/")).then(|| name.to_owned())
    })
}
