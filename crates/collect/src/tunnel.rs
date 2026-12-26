//! Types of the tunnels between two servers, shared by the process of the direct TLS tunnel (rokan-tunnel), the agent
//! and the app. A peer is known by its Ed25519 public key, written as the base64 of its 44-byte SubjectPublicKeyInfo.
//! All such texts begin with the same 16 characters, so `PublicKey::short`, the name of a peer in a log, takes the first
//! 8 that follow them.
//!
//! One side of a rule is the entry, which listens for visitors, and the other the exit, which connects to the service.
//! They share the rule's number and nothing else: an exit never learns an address from the entry.
//! An entry with a `source` serves visitors from that address or network only.
//! `received` counts bytes that came through the tunnel, `sent` bytes that went into it, both without any overhead.
//! `rtt` is in microseconds, `since` and `handshake` in Unix seconds.
//!
//! After an update the agent and the tunnel process can be of different versions for as long as connections last. So a
//! field that is added to `Config` or `Status` later must have a default, and one of `Config` must be left out while it
//! has that default, because the process refuses fields it does not know.
//!
//! The types from `TunnelState` on are what the agent keeps and answers. `revision` changes with every change to the
//! tunnels; a change names the one it was made from. `status` and `listen` are missing while the process does not answer.
//! `now` is the server's clock, against which `down`, `handshake` and `since` are to be read.
//!
//! `TunnelKind` holds what is the peer's own in each kind of tunnel. A WireGuard peer keeps its `PublicKey` as its name
//! and has a `WireGuardKey` and a tunnel address besides. `TunnelPeer::transport` is what the packets of a tunnel travel
//! in: WireGuard uses UDP, as QUIC does. `dial` is `host:port` in both kinds.
//! The kernel counts WireGuard's `traffic` for a whole peer and nothing for a rule, so `rules` of its status is empty,
//! and `down` is missing. A `WireGuardOffer` has a `key` while `support` is `Ready`, a `port` also while it is `Tools`, and
//! an `address` as soon as the server has one. `networks` are the routes of the server that the range of tunnel addresses must not overlap.
//!
//! What a setup added to the firewall of a server is recorded with what it was added for: `opened` of a rule for the
//! port of its entry, `opened` of a peer for the server's own port. Only such rules are taken away again. The process
//! is not told, and nothing else is made of it here.

use std::net::{IpAddr, Ipv4Addr};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

use crate::network::Network;

/// Connections, or flows of UDP, that one rule carries at once.
pub const RULE_CONNECTIONS: u32 = 1024;

const SPKI: [u8; 12] = [0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00];

/// A host name or an address, an IPv6 address without brackets. An agent asks for no other name.
pub fn is_host(text: &str) -> bool {
    let name = |byte: u8| byte.is_ascii_alphanumeric() || b"-._".contains(&byte);
    text.parse::<IpAddr>().is_ok() || !text.is_empty() && text.len() <= 253 && text.bytes().all(name)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    pub fn from_spki(bytes: &[u8]) -> Option<Self> {
        bytes.strip_prefix(&SPKI)?.try_into().ok().map(Self)
    }

    pub fn from_raw(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn short(&self) -> String {
        STANDARD.encode(&self.0[..6])
    }
}

impl TryFrom<String> for PublicKey {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        STANDARD
            .decode(text)
            .ok()
            .and_then(|bytes| Self::from_spki(&bytes))
            .ok_or("not an Ed25519 public key")
    }
}

impl From<PublicKey> for String {
    fn from(key: PublicKey) -> Self {
        STANDARD.encode([&SPKI[..], &key.0].concat())
    }
}

/// A Curve25519 public key as `wg` writes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WireGuardKey([u8; 32]);

impl TryFrom<String> for WireGuardKey {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let bytes = STANDARD.decode(text).ok().and_then(|bytes| bytes.try_into().ok());
        bytes.map(Self).ok_or("not a WireGuard key")
    }
}

impl From<WireGuardKey> for String {
    fn from(key: WireGuardKey) -> Self {
        STANDARD.encode(key.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Config {
    pub listen: Option<u16>,
    pub peers: Vec<Peer>,
}

/// `dial` is `host:port`; without it the peer comes to us.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Peer {
    pub key: PublicKey,
    pub dial: Option<String>,
    pub transport: Transport,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Tcp,
    Quic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Rule {
    pub id: u32,
    pub protocol: Protocol,
    pub side: Side,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Tcp,
    Udp,
}

/// An exit without an address tries 127.0.0.1, then ::1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Side {
    Entry { port: u16, source: Option<Network> },
    Exit { address: Option<IpAddr>, port: u16 },
}

/// `refused` counts the connections closed at the tunnel's own port because too many had not authenticated yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Status {
    pub version: String,
    pub since: u64,
    pub listen: ListenFaults,
    pub refused: u64,
    pub peers: Vec<PeerStatus>,
}

/// The faults of the tunnel's own port, which is open over the transports that a peer comes in with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct ListenFaults {
    pub tcp: Option<ListenFault>,
    pub quic: Option<ListenFault>,
}

impl ListenFaults {
    pub fn over(&self, transport: Transport) -> Option<ListenFault> {
        match transport {
            Transport::Tcp => self.tcp,
            Transport::Quic => self.quic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenFault {
    PortInUse,
    Failed,
}

/// `down` is since when the link has not been up. It begins with the first attempt and is missing while the link is up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PeerStatus {
    pub key: PublicKey,
    pub link: LinkState,
    pub down: Option<u64>,
    pub handshake: Option<u64>,
    pub rtt: Option<u32>,
    pub rules: Vec<RuleStatus>,
    pub traffic: Option<Traffic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Traffic {
    pub received: u64,
    pub sent: u64,
}

/// `Refused`: something answers, but one of the two does not accept the other's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Up,
    Connecting,
    Unreachable,
    Refused,
}

/// `refused` counts what exceeded the rule's limit: connections, and for UDP packets that would have begun a flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct RuleStatus {
    pub id: u32,
    pub active: u32,
    pub refused: u64,
    pub received: u64,
    pub sent: u64,
    pub fault: Option<RuleFault>,
}

/// `Unknown`: the other side does not know the rule. `Target`: nothing answers at the exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleFault {
    PortInUse,
    Unknown,
    Target,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TunnelState {
    pub revision: u64,
    pub now: u64,
    pub key: Option<PublicKey>,
    pub port: Option<u16>,
    pub listen: ListenFaults,
    pub wireguard: Option<WireGuardOwn>,
    pub tunnels: Vec<Tunnel>,
}

/// This server's side of its WireGuard tunnels. `up`: the interface is there, and so is the file that brings it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct WireGuardOwn {
    pub key: WireGuardKey,
    pub address: Ipv4Addr,
    pub port: u16,
    pub up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Tunnel {
    pub peer: TunnelPeer,
    pub status: Option<PeerStatus>,
}

/// What the other server has to know about this one. With a `peer` in the request, `resolved` is where this server
/// finds that name and `egress` the local address it would use towards it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TunnelOffer {
    pub key: PublicKey,
    pub port: u16,
    pub resolved: Option<IpAddr>,
    pub egress: Option<IpAddr>,
    pub wireguard: WireGuardOffer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct WireGuardOffer {
    pub support: WireGuardSupport,
    pub port: Option<u16>,
    pub key: Option<WireGuardKey>,
    pub address: Option<Ipv4Addr>,
    pub networks: Vec<Network>,
}

/// `Tools`: packages are missing. `Kernel`: the kernel has no WireGuard. `Foreign`: the name of our interface is taken
/// by something that is not ours. `Lost`: the key that this server had is missing or damaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireGuardSupport {
    Ready,
    Tools,
    Kernel,
    Foreign,
    Lost,
}

/// A peer as the app describes it: `host` is the app's own mark for the other server, `name` what it is called there.
/// `opened` is the rule that lets it in on this server's port over its transport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct TunnelPeer {
    pub key: PublicKey,
    pub host: Option<String>,
    pub name: String,
    pub dial: Option<String>,
    pub kind: TunnelKind,
    pub opened: Option<Opening>,
    pub rules: Vec<TunnelRule>,
}

impl TunnelPeer {
    pub fn transport(&self) -> Transport {
        match self.kind {
            TunnelKind::Direct { transport } => transport,
            TunnelKind::WireGuard { .. } => Transport::Quic,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TunnelKind {
    Direct { transport: Transport },
    WireGuard { key: WireGuardKey, address: Ipv4Addr },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Opening {
    pub source: Option<IpAddr>,
}

/// `Rule` with what it leads to. `opened`: the firewall lets visitors in by a rule for just this port, protocol and
/// source, which came with the entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct TunnelRule {
    pub id: u32,
    pub protocol: Protocol,
    pub side: Side,
    pub opened: bool,
    pub service: Option<TunnelService>,
}

/// The service behind the exit, kept on both sides for display only. `name` is that of its process, `unit` what
/// systemd calls it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct TunnelService {
    pub address: Option<IpAddr>,
    pub port: u16,
    pub name: Option<String>,
    pub unit: Option<String>,
}

#[test]
fn keys_are_the_base64_of_their_spki() {
    let key = PublicKey([7; 32]);
    let text = serde_json::to_string(&key).unwrap();
    assert_eq!(text, "\"MCowBQYDK2VwAyEABwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\"");
    assert_eq!(serde_json::from_str::<PublicKey>(&text).unwrap(), key);
    assert_eq!(key.short(), "BwcHBwcH");
    assert!(text[17..].starts_with(&key.short()));
    for bad in ["\"\"", "\"BwcH\"", "\"MCowBQYDK2VwAyEABwc=\"", &text.replace("K2Vw", "K2Vu"), "7"] {
        assert!(serde_json::from_str::<PublicKey>(bad).is_err(), "{bad}");
    }
}

#[test]
fn wireguard_keys_are_44_characters() {
    let text = "\"BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\"";
    let key: WireGuardKey = serde_json::from_str(text).unwrap();
    assert_eq!(key, WireGuardKey([7; 32]));
    assert_eq!(serde_json::to_string(&key).unwrap(), text);
    for bad in [
        "\"\"",
        "\"BwcH\"",
        &text.replace("BwcHBwcHBwcH", "BwcHBwc\\nHBwcH"),
        &text.replace('=', ""),
        "7",
    ] {
        assert!(serde_json::from_str::<WireGuardKey>(bad).is_err(), "{bad}");
    }
}
