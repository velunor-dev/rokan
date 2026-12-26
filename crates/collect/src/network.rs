//! One address or one network in CIDR form. The host bits of a network are cleared, and a single address keeps no
//! prefix, not even one of its full length, so that a text can be compared with what a firewall prints. An IPv4 address counts as the same in its
//! IPv4-mapped IPv6 form, in which a dual-stack socket reports it.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Network {
    address: IpAddr,
    prefix: Option<u8>,
}

impl Network {
    pub fn contains(&self, address: IpAddr) -> bool {
        self.covers(&address.into())
    }

    pub fn covers(&self, other: &Self) -> bool {
        let ((base, prefix), (inner, width)) = (self.canonical(), other.canonical());
        let common = match (base, inner) {
            (IpAddr::V4(a), IpAddr::V4(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros(),
            (IpAddr::V6(a), IpAddr::V6(b)) => (a.to_bits() ^ b.to_bits()).leading_zeros(),
            _ => return false,
        };
        width >= prefix && common >= u32::from(prefix)
    }

    fn canonical(&self) -> (IpAddr, u8) {
        let prefix = self.prefix.unwrap_or(bits(self.address));
        let address = self.address.to_canonical();
        (address, prefix - (bits(self.address) - bits(address)))
    }
}

fn bits(address: IpAddr) -> u8 {
    if address.is_ipv4() { 32 } else { 128 }
}

impl From<IpAddr> for Network {
    fn from(address: IpAddr) -> Self {
        Self { address, prefix: None }
    }
}

impl FromStr for Network {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let parse = || {
            let Some((address, prefix)) = text.split_once('/') else {
                return text.parse::<IpAddr>().ok().map(Self::from);
            };
            let address = address.parse::<IpAddr>().ok()?;
            let prefix = prefix.parse::<u8>().ok()?;
            let shift = u32::from(bits(address).checked_sub(prefix)?);
            let address = match address {
                IpAddr::V4(ip) => IpAddr::V4((ip.to_bits() & u32::MAX.checked_shl(shift).unwrap_or(0)).into()),
                IpAddr::V6(ip) => IpAddr::V6((ip.to_bits() & u128::MAX.checked_shl(shift).unwrap_or(0)).into()),
            };
            Some(Self {
                address,
                prefix: (shift > 0).then_some(prefix),
            })
        };
        parse().ok_or("not an address or a network")
    }
}

impl TryFrom<String> for Network {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Network> for String {
    fn from(network: Network) -> Self {
        network.to_string()
    }
}

impl fmt::Display for Network {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.address)?;
        self.prefix.map_or(Ok(()), |prefix| write!(f, "/{prefix}"))
    }
}

#[test]
fn texts_are_brought_into_one_form() {
    for (text, form) in [
        ("192.0.2.7", "192.0.2.7"),
        ("192.0.2.7/24", "192.0.2.0/24"),
        ("192.0.2.7/32", "192.0.2.7"),
        ("2001:db8::1/128", "2001:db8::1"),
        ("192.0.2.7/0", "0.0.0.0/0"),
        ("2001:DB8:0::1", "2001:db8::1"),
        ("2001:db8::1/64", "2001:db8::/64"),
        ("::1/0", "::/0"),
    ] {
        let network: Network = text.parse().unwrap();
        assert_eq!(network.to_string(), form);
        assert_eq!(serde_json::from_str::<Network>(&serde_json::to_string(&network).unwrap()).unwrap(), network);
    }
    for text in [
        "",
        "/",
        "192.0.2.0/33",
        "192.0.2.0/",
        "192.0.2.0/-1",
        "192.0.2.0/24/24",
        "2001:db8::/129",
        "example.com",
        " 192.0.2.1",
    ] {
        assert!(text.parse::<Network>().is_err(), "{text:?}");
        assert!(serde_json::from_value::<Network>(text.into()).is_err(), "{text:?}");
    }
}

#[test]
fn a_network_contains_its_addresses() {
    for (network, inside, outside) in [
        (
            "192.0.2.0/24",
            vec!["192.0.2.255", "::ffff:192.0.2.1"],
            vec!["192.0.3.0", "2001:db8::1", "::c000:201"],
        ),
        ("192.0.2.1", vec!["192.0.2.1", "::ffff:192.0.2.1"], vec!["192.0.2.2"]),
        ("::ffff:192.0.2.0/120", vec!["192.0.2.9", "::ffff:192.0.2.9"], vec!["192.0.3.9"]),
        ("0.0.0.0/0", vec!["198.51.100.1", "::ffff:198.51.100.1"], vec!["2001:db8::1"]),
        ("2001:db8:1::/48", vec!["2001:db8:1:ffff::1"], vec!["2001:db8:2::1", "192.0.2.1"]),
        ("::/0", vec!["2001:db8::1"], vec!["192.0.2.1", "::ffff:192.0.2.1"]),
    ] {
        let network: Network = network.parse().unwrap();
        for (addresses, expected) in [(inside, true), (outside, false)] {
            for address in addresses {
                assert_eq!(network.contains(address.parse().unwrap()), expected, "{network} {address}");
            }
        }
    }
    let wide: Network = "192.0.2.0/24".parse().unwrap();
    let narrow: Network = "192.0.2.128/25".parse().unwrap();
    assert!(wide.covers(&narrow) && !narrow.covers(&wide));
}
