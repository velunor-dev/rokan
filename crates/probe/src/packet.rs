//! The IPv6 kernel supplies the pseudo-header checksum. Quoted packets may
//! contain only the first eight transport bytes, even with IPv4 options.
//! A quote counts only if it was sent to our target: a local port is soon used
//! again by a connection to another one. The connection itself reports a port
//! that the target refused.
use crate::{trace::Answer, verdict};
use rokan_collect::route::RouteMethod;
use std::net::IpAddr;

pub fn echo(v6: bool, id: u16, seq: u16) -> [u8; 10] {
    let mut bytes = [0; 10];
    bytes[0] = if v6 { 128 } else { 8 };
    if !v6 {
        let sum = u32::from(id) + 0x800;
        bytes[2..4].copy_from_slice(&(!(sum as u16).wrapping_add((sum >> 16) as u16)).to_be_bytes());
    }
    bytes[4..6].copy_from_slice(&id.to_be_bytes());
    bytes[6..8].copy_from_slice(&seq.to_be_bytes());
    bytes[8..].copy_from_slice(&(!seq).to_be_bytes());
    bytes
}

fn payload(p: &[u8], v6: bool, protocol: u8) -> Option<&[u8]> {
    if v6 {
        if *p.first()? >> 4 != 6 || *p.get(6)? != protocol {
            return None;
        }
        p.get(40..)
    } else {
        let header = *p.first()?;
        if header >> 4 != 4 || header & 15 < 5 || *p.get(9)? != protocol || p[6] & 31 != 0 || p[7] != 0 {
            return None;
        }
        p.get(usize::from(header & 15) * 4..)
    }
}

/// The sequence of an echo or the local port of a connection.
pub fn parse(p: &[u8], from: IpAddr, target: IpAddr, method: RouteMethod, id: u16) -> Option<(u16, Answer)> {
    let v6 = target.is_ipv6();
    let icmp = if v6 { 58 } else { 1 };
    let p = if v6 { p } else { payload(p, false, icmp)? };
    let word = |b: &[u8]| u16::from_be_bytes([b[0], b[1]]);
    let head = p.get(..8)?;
    if matches!((v6, head[0], head[1]), (false, 0, 0) | (true, 129, 0)) {
        return (method == RouteMethod::Icmp && from == target && word(&head[4..]) == id).then(|| (word(&head[6..]), Answer::Arrived));
    }
    let answer = verdict::icmp(v6, head[0], head[1])?;
    let quoted = &p[8..];
    let ours = match target {
        IpAddr::V4(ip) => quoted.get(16..20)? == ip.octets(),
        IpAddr::V6(ip) => quoted.get(24..40)? == ip.octets(),
    };
    if !ours {
        return None;
    }
    let RouteMethod::Tcp { port } = method else {
        let echo = payload(quoted, v6, icmp)?.get(..8)?;
        return (echo[..2] == [if v6 { 128 } else { 8 }, 0] && word(&echo[4..]) == id).then(|| (word(&echo[6..]), answer));
    };
    let ports = payload(quoted, v6, 6)?.get(..8)?;
    let refused = from == target && matches!((v6, head[0], head[1]), (false, 3, 3) | (true, 1, 4));
    (word(&ports[2..]) == port && !refused).then(|| (word(ports), answer))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checksum_is_the_same_for_every_sequence() {
        for v6 in [false, true] {
            let first = echo(v6, 42, 0);
            for seq in 0..=u16::MAX {
                let p = echo(v6, 42, seq);
                assert_eq!(p[2..4], first[2..4]);
                assert_eq!(&p[6..8], &seq.to_be_bytes());
                assert_eq!(&p[8..], &(!seq).to_be_bytes());
            }
        }
    }
    fn error(target: IpAddr, kind: u8, code: u8, port: Option<u16>) -> Vec<u8> {
        let (v6, icmp) = (target.is_ipv6(), if target.is_ipv6() { 58 } else { 1 });
        let ip = |protocol| {
            let mut ip = vec![0; if v6 { 40 } else { 24 }];
            ip[0] = if v6 { 0x60 } else { 0x46 };
            ip[if v6 { 6 } else { 9 }] = protocol;
            match target {
                IpAddr::V4(to) => ip[16..20].copy_from_slice(&to.octets()),
                IpAddr::V6(to) => ip[24..].copy_from_slice(&to.octets()),
            }
            ip
        };
        let mut p = if v6 { vec![] } else { ip(icmp) };
        p.extend([kind, code, 0, 0, 0, 0, 0, 0]);
        p.extend(ip(if port.is_some() { 6 } else { icmp }));
        match port {
            Some(port) => p.extend([[0, 7], port.to_be_bytes(), [0, 0], [0, 0]].concat()),
            None => p.extend(&echo(v6, 42, 7)[..8]),
        }
        p
    }
    const TCP: RouteMethod = RouteMethod::Tcp { port: 22 };
    fn addresses() -> [[IpAddr; 2]; 2] {
        [["192.0.2.1", "192.0.2.2"], ["2001:db8::1", "2001:db8::2"]].map(|pair| pair.map(|ip| ip.parse().unwrap()))
    }
    #[test]
    fn malformed_answers_are_ignored() {
        for [target, router] in addresses() {
            let expired = if target.is_ipv6() { 3 } else { 11 };
            for (method, port) in [(RouteMethod::Icmp, None), (TCP, Some(22))] {
                let mut p = error(target, expired, 0, port);
                assert_eq!(parse(&p, router, target, method, 42), Some((7, Answer::Hop)));
                for i in 0..p.len() {
                    assert_eq!(parse(&p[..i], router, target, method, 42), None);
                }
                let protocol = if target.is_ipv6() { 8 + 6 } else { 24 + 8 + 9 };
                p[protocol] = 17;
                assert_eq!(parse(&p, router, target, method, 42), None);
            }
            assert_eq!(parse(&error(target, expired, 0, None), router, target, RouteMethod::Icmp, 43), None);
        }
    }
    #[test]
    fn errors_about_another_target_are_ignored() {
        for [target, other] in addresses() {
            let expired = if target.is_ipv6() { 3 } else { 11 };
            for (method, port) in [(RouteMethod::Icmp, None), (TCP, Some(22))] {
                assert_eq!(parse(&error(other, expired, 0, port), other, target, method, 42), None, "{method:?}");
            }
            assert_eq!(parse(&error(target, expired, 0, Some(23)), other, target, TCP, 42), None);
        }
    }
    #[test]
    fn port_refused_by_the_target_is_left_to_the_connection() {
        for [target, router] in addresses() {
            let (kind, code) = if target.is_ipv6() { (1, 4) } else { (3, 3) };
            let p = error(target, kind, code, Some(22));
            assert_eq!(parse(&p, target, target, TCP, 42), None);
            assert_eq!(parse(&p, router, target, TCP, 42), Some((7, Answer::Blocked)));
        }
    }
}
