//! What the end of a connection attempt says. A firewall on the way can refuse
//! with an ICMP error, and the systems report that as a refused connection
//! too. Only a refusal without an ICMP error from another address comes from
//! the target. A connection that was reset at once had been made. A refusal
//! reported by connect itself leaves no error on the socket, only no peer.
use crate::trace::Answer;
use std::io::ErrorKind;
use std::net::IpAddr;

#[cfg(unix)]
pub fn error(stream: &std::net::TcpStream) -> std::io::Result<Option<ErrorKind>> {
    let error = stream.take_error()?.map(|e| e.kind());
    Ok(error.or_else(|| stream.peer_addr().is_err().then_some(ErrorKind::ConnectionRefused)))
}

pub fn icmp(v6: bool, kind: u8, code: u8) -> Option<Answer> {
    match (v6, kind, code) {
        (false, 11, 0) | (true, 3, 0) => Some(Answer::Hop),
        (false, 3, _) | (true, 1, _) => Some(Answer::Blocked),
        _ => None,
    }
}

pub fn connection(target: IpAddr, error: Option<ErrorKind>, icmp: Option<(IpAddr, Answer)>) -> Option<(IpAddr, Answer)> {
    match error {
        None | Some(ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe) => Some((target, Answer::Arrived)),
        Some(ErrorKind::ConnectionRefused) => icmp.filter(|(from, _)| *from != target).or(Some((target, Answer::Refused))),
        Some(_) => icmp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refusal_of_a_firewall_is_not_the_target() {
        let [target, router] = [1, 2].map(|n| IpAddr::from([192, 0, 2, n]));
        let [arrived, refused] = [Answer::Arrived, Answer::Refused].map(|answer| Some((target, answer)));
        let [here, there] = [target, router].map(|ip| Some((ip, Answer::Blocked)));
        for (error, icmp, expected) in [
            (None, None, arrived),
            (Some(ErrorKind::ConnectionReset), None, arrived),
            (Some(ErrorKind::BrokenPipe), None, arrived),
            (Some(ErrorKind::ConnectionRefused), None, refused),
            (Some(ErrorKind::ConnectionRefused), here, refused),
            (Some(ErrorKind::ConnectionRefused), there, there),
            (Some(ErrorKind::HostUnreachable), here, here),
            (Some(ErrorKind::HostUnreachable), there, there),
            (Some(ErrorKind::HostUnreachable), None, None),
        ] {
            assert_eq!(connection(target, error, icmp), expected, "{error:?} {icmp:?}");
        }
    }
}
