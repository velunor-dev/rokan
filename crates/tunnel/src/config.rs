//! `config.json` and `key` in the directory of the process. The agent writes both. `check` refuses what the process
//! cannot act on; the agent asks it before it writes, and checks everything that depends on the host itself.

use std::collections::HashSet;
use std::net::Ipv6Addr;
use std::path::Path;
use std::{fs, io};

pub use rokan_collect::tunnel::is_host;
use rokan_collect::tunnel::{Config, Protocol, Side, Transport};

/// Host and port of `host:port`, an IPv6 address in brackets.
pub fn split(dial: &str) -> Option<(&str, u16)> {
    let (host, port) = dial.rsplit_once(':')?;
    let port = port.parse().ok().filter(|port| *port != 0)?;
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.strip_suffix(']').filter(|host| host.parse::<Ipv6Addr>().is_ok())?,
        None => Some(host).filter(|host| !host.contains(':') && is_host(host))?,
    };
    Some((host, port))
}

pub(crate) fn load(directory: &Path) -> io::Result<(Config, Vec<u8>)> {
    let config: Config = serde_json::from_slice(&fs::read(directory.join("config.json"))?)?;
    check(&config).map_err(io::Error::other)?;
    Ok((config, fs::read(directory.join("key"))?))
}

pub fn check(config: &Config) -> Result<(), &'static str> {
    if config.listen == Some(0) {
        return Err("port 0");
    }
    let mut keys = HashSet::new();
    for peer in &config.peers {
        if !keys.insert(&peer.key) {
            return Err("a peer appears twice");
        }
        match &peer.dial {
            Some(dial) => split(dial).map(|_| ()).ok_or("an address to dial is not host:port")?,
            None if config.listen.is_none() => return Err("a peer that comes to us needs a port to listen on"),
            None => {}
        }
        let mut ids = HashSet::new();
        for rule in &peer.rules {
            if !ids.insert(rule.id) {
                return Err("a rule number appears twice");
            }
            if rule.protocol == Protocol::Udp && peer.transport == Transport::Tcp {
                return Err("a UDP rule needs QUIC");
            }
            if let Side::Entry { port: 0, .. } | Side::Exit { port: 0, .. } = rule.side {
                return Err("port 0");
            }
        }
    }
    Ok(())
}
