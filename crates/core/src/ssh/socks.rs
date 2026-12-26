//! Unauthenticated SOCKS5 CONNECT for dynamic loopback forwards.
//!
//! Treat clients as untrusted. The caller bounds the entire negotiation. Read only
//! the request so pipelined payload survives. Pass names through for remote lookup
//! but reject NUL: OpenSSH can drop the whole transport on it. Reply with a zero
//! bound address because SSH does not report the outgoing socket address.

use std::net::{Ipv4Addr, Ipv6Addr};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reply {
    Succeeded = 0,
    GeneralFailure = 1,
    ConnectionRefused = 5,
    CommandNotSupported = 7,
    AddressNotSupported = 8,
}

pub(super) async fn negotiate<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S) -> Option<(String, u16)> {
    let [version] = read(stream).await?;
    if version != 5 {
        return None;
    }
    let [count] = read(stream).await?;
    let mut methods = vec![0; usize::from(count)];
    stream.read_exact(&mut methods).await.ok()?;
    if !methods.contains(&0) {
        let _ = stream.write_all(&[5, 0xff]).await;
        return None;
    }
    stream.write_all(&[5, 0]).await.ok()?;
    let [version, command, reserved, kind] = read(stream).await?;
    if version != 5 || reserved != 0 {
        return None;
    }
    let host = match kind {
        1 => Some(Ipv4Addr::from(read::<4, _>(stream).await?).to_string()),
        3 => {
            let [len] = read(stream).await?;
            let mut name = vec![0; usize::from(len)];
            stream.read_exact(&mut name).await.ok()?;
            String::from_utf8(name).ok().filter(|name| !name.is_empty() && !name.contains('\0'))
        }
        4 => Some(Ipv6Addr::from(read::<16, _>(stream).await?).to_string()),
        _ => return refuse(stream, Reply::AddressNotSupported).await,
    };
    let port = u16::from_be_bytes(read(stream).await?);
    if command != 1 {
        return refuse(stream, Reply::CommandNotSupported).await;
    }
    match host {
        Some(host) if port != 0 => Some((host, port)),
        _ => refuse(stream, Reply::AddressNotSupported).await,
    }
}

pub(super) async fn reply<S: AsyncWrite + Unpin>(stream: &mut S, reply: Reply) -> std::io::Result<()> {
    stream.write_all(&[5, reply as u8, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

async fn read<const N: usize, S: AsyncRead + Unpin>(stream: &mut S) -> Option<[u8; N]> {
    let mut buf = [0; N];
    stream.read_exact(&mut buf).await.ok()?;
    Some(buf)
}

async fn refuse<S: AsyncWrite + Unpin>(stream: &mut S, refusal: Reply) -> Option<(String, u16)> {
    let _ = reply(stream, refusal).await;
    None
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};
    use tokio::time::timeout;

    use super::*;
    use crate::testing::WAIT;

    const GREETING: [u8; 3] = [5, 1, 0];
    const CHOSEN: [u8; 2] = [5, 0];

    fn request(command: u8, address: &[u8], port: [u8; 2]) -> Vec<u8> {
        [&GREETING[..], &[5, command, 0], address, &port].concat()
    }

    fn domain(name: &[u8]) -> Vec<u8> {
        [&[3, name.len() as u8][..], name].concat()
    }

    fn answer(reply: u8) -> Vec<u8> {
        [&CHOSEN[..], &[5, reply, 0, 1, 0, 0, 0, 0, 0, 0]].concat()
    }

    async fn run(input: &[u8], end: bool) -> (Option<(String, u16)>, Vec<u8>) {
        let (mut client, mut server) = duplex(1024);
        client.write_all(input).await.unwrap();
        if end {
            client.shutdown().await.unwrap();
        }
        let negotiated = timeout(WAIT, negotiate(&mut server)).await.expect("negotiate never returned");
        drop(server);
        let mut written = Vec::new();
        client.read_to_end(&mut written).await.unwrap();
        (negotiated, written)
    }

    #[tokio::test]
    async fn connect_ipv4_domain_ipv6() {
        let ipv6 = [&[4][..], &[0x20, 0x01, 0x0d, 0xb8], &[0; 11], &[1]].concat();
        let cases = [
            (request(1, &[1, 192, 0, 2, 7], [0x1f, 0x90]), "192.0.2.7", 8080),
            (
                [&[5, 2, 2, 0][..], &request(1, &domain(b"example.test"), [0, 80])[3..]].concat(),
                "example.test",
                80,
            ),
            (request(1, &ipv6, [1, 187]), "2001:db8::1", 443),
        ];
        for (input, host, port) in cases {
            let (negotiated, written) = run(&input, true).await;
            assert_eq!(negotiated, Some((host.to_owned(), port)));
            assert_eq!(written, CHOSEN, "{host}");
        }
    }

    #[tokio::test]
    async fn malformed_input() {
        let ipv4 = [1, 192, 0, 2, 7];
        let cases = [
            ("version 4", vec![4, 1, 0, 80, 192, 0, 2, 7, 0], vec![]),
            ("no acceptable method", vec![5, 1, 2], vec![5, 0xff]),
            ("bind", request(2, &ipv4, [0, 80]), answer(7)),
            ("udp associate", request(3, &ipv4, [0, 80]), answer(7)),
            ("address type 5", request(1, &[5, 1, 2, 3, 4], [0, 80]), answer(8)),
            ("empty domain", request(1, &domain(b""), [0, 80]), answer(8)),
            ("domain not utf-8", request(1, &domain(&[0xff, 0xfe]), [0, 80]), answer(8)),
            ("nul in domain", request(1, &domain(b"a\0b"), [0, 80]), answer(8)),
            ("port 0", request(1, &ipv4, [0, 0]), answer(8)),
            ("request version 4", [&GREETING[..], &[4, 1, 0], &ipv4, &[0, 80]].concat(), CHOSEN.to_vec()),
            ("reserved not 0", [&GREETING[..], &[5, 1, 1], &ipv4, &[0, 80]].concat(), CHOSEN.to_vec()),
            ("eof in the greeting", vec![5, 2, 0], vec![]),
            ("eof in the request", [&GREETING[..], &[5, 1, 0, 1, 192, 0]].concat(), CHOSEN.to_vec()),
        ];
        for (name, input, expected) in cases {
            let (negotiated, written) = run(&input, true).await;
            assert_eq!(negotiated, None, "{name}");
            assert_eq!(written, expected, "{name}");
        }
        assert_eq!(run(&[4], false).await, (None, vec![]), "version 4 with the write side left open");
    }

    #[tokio::test]
    async fn early_data_is_kept() {
        let (mut client, mut server) = duplex(1024);
        client
            .write_all(&[request(1, &domain(b"example.test"), [0, 80]), b"GET /".to_vec()].concat())
            .await
            .unwrap();
        let negotiated = timeout(WAIT, negotiate(&mut server)).await.expect("negotiate never returned");
        assert_eq!(negotiated, Some(("example.test".to_owned(), 80)));
        let mut early = [0; 5];
        timeout(WAIT, server.read_exact(&mut early)).await.expect("the early data is gone").unwrap();
        assert_eq!(&early, b"GET /");
    }
}
