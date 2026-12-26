//! First-hop SOCKS5 and HTTP CONNECT. Fetch credentials before network access and outside the
//! shared connection and negotiation deadline. Send unresolved target names to the proxy.
//!
//! Preallocate zeroizing HTTP credential and request buffers to avoid leaving copies on growth.
//! Never expose the response body in errors. Replay bytes after the bounded header before
//! reading the socket since they may already contain the SSH identification.
//!
//! shortcut: tokio-socks copies the SOCKS5 username and password into its own buffer, which is not
//! zeroized; upgrade when tokio-socks wipes it or when SOCKS5 is written in-house.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use tokio::io::{AsyncReadExt, AsyncWriteExt, Chain, Join, join};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpStream, lookup_host};
use tokio::time::timeout;
use tokio_socks::tcp::Socks5Stream;
use zeroize::Zeroizing;

use crate::auth::AuthError;
use crate::transport::{ConnectError, ProxyKind, ProxySpec, Timeouts};
use crate::{Endpoint, Interaction};

const MAX_HEAD: usize = 8 * 1024;

pub(crate) type ProxyStream = Join<Chain<Cursor<Vec<u8>>, OwnedReadHalf>, OwnedWriteHalf>;

pub(crate) async fn connect(proxy: &ProxySpec, target: &Endpoint, timeouts: &Timeouts, interaction: &dyn Interaction) -> Result<ProxyStream, ConnectError> {
    let password = match &proxy.user {
        None => None,
        Some(_) => Some(
            interaction
                .proxy_password()
                .await
                .and_then(|password| password.ok_or(AuthError::Cancelled))
                .map_err(|error| ConnectError::Auth { hop: 0, error })?,
        ),
    };
    let credentials = proxy.user.as_deref().zip(password.as_deref().map(String::as_str));
    let negotiate = async {
        match proxy.kind {
            ProxyKind::Socks5 => socks5(&proxy.endpoint, target, credentials).await.map(|tcp| (tcp, Vec::new())),
            ProxyKind::Http => http(&proxy.endpoint, target, credentials).await,
        }
    };
    let (tcp, early) = timeout(timeouts.connect, negotiate).await.map_err(|_| ConnectError::Timeout { hop: 0 })??;
    tcp.set_nodelay(true).map_err(|error| ConnectError::Io {
        hop: 0,
        error: error.to_string(),
    })?;
    let (read, write) = tcp.into_split();
    Ok(join(Cursor::new(early).chain(read), write))
}

fn failed(error: impl Into<String>) -> ConnectError {
    ConnectError::Proxy { error: error.into() }
}

async fn socks5(proxy: &Endpoint, target: &Endpoint, credentials: Option<(&str, &str)>) -> Result<TcpStream, ConnectError> {
    let addrs = lookup_host((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|error| failed(format!("socks5 connect: {error}")))?
        .collect::<Vec<_>>();
    let target = (target.host.as_str(), target.port);
    let stream = match credentials {
        None => Socks5Stream::connect(addrs.as_slice(), target).await,
        Some((user, password)) => Socks5Stream::connect_with_password(addrs.as_slice(), target, user, password).await,
    };
    stream.map(Socks5Stream::into_inner).map_err(|error| failed(format!("socks5: {error}")))
}

async fn http(proxy: &Endpoint, target: &Endpoint, credentials: Option<(&str, &str)>) -> Result<(TcpStream, Vec<u8>), ConnectError> {
    let mut tcp = TcpStream::connect((proxy.host.as_str(), proxy.port))
        .await
        .map_err(|error| failed(format!("http connect: {error}")))?;
    tcp.write_all(&request(target, credentials)?)
        .await
        .map_err(|error| failed(format!("http request: {error}")))?;
    let mut head = vec![0u8; MAX_HEAD];
    let mut len = 0;
    let end = loop {
        if let Some(end) = head[..len].windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
        if len == MAX_HEAD {
            return Err(failed("http response: head exceeds 8 KiB"));
        }
        match tcp.read(&mut head[len..]).await {
            Ok(0) => return Err(failed("http response: connection closed")),
            Ok(n) => len += n,
            Err(error) => return Err(failed(format!("http response: {error}"))),
        }
    };
    match status(&head[..end]) {
        Some(code) if (200..300).contains(&code) => {}
        Some(code) => return Err(failed(format!("http response: status {code}"))),
        None => return Err(failed("http response: malformed status line")),
    }
    head.truncate(len);
    head.drain(..end);
    Ok((tcp, head))
}

fn request(target: &Endpoint, credentials: Option<(&str, &str)>) -> Result<Zeroizing<Vec<u8>>, ConnectError> {
    let authority = target.authority();
    let plain = credentials.map(|(user, password)| Zeroizing::new([user.as_bytes(), b":", password.as_bytes()].concat()));
    let encoded = plain.as_ref().map_or(0, |plain| plain.len().div_ceil(3) * 4);
    let mut request = Zeroizing::new(Vec::with_capacity(2 * authority.len() + encoded + 64));
    request.extend_from_slice(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n").as_bytes());
    if let Some(plain) = plain {
        request.extend_from_slice(b"Proxy-Authorization: Basic ");
        let start = request.len();
        request.resize(start + encoded, 0);
        STANDARD
            .encode_slice(&*plain, &mut request[start..])
            .map_err(|_| failed("http request: credentials too long"))?;
        request.extend_from_slice(b"\r\n");
    }
    request.extend_from_slice(b"\r\n");
    Ok(request)
}

fn status(head: &[u8]) -> Option<u16> {
    let line = head.split(|&b| b == b'\n').next()?;
    let mut parts = std::str::from_utf8(line).ok()?.trim_end().split(' ');
    let version = parts.next()?;
    let code = parts.next()?;
    if !version.starts_with("HTTP/1.") || code.len() != 3 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    code.parse().ok()
}
