//! Only the fixed HTTP/1.1 exchanges are supported. Bound the entire header block,
//! retain the body length and close flag. Only a window deadline counts an unfinished
//! payload. Rejected requests never contribute bytes from that request.
//! Guard the underlying socket so rustls and buffered I/O also observe cancellation.
//! Socket timeouts are checkpoints. The shared window sets the transfer deadline.
//! Reuse the agent's ring backend. It lacks post-quantum algorithms and rustls
//! deprecated its provider in 0.23.48.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::{ClientConfig, ClientConnection, RootCertStore, Stream};

use super::enabled::Window;
use crate::{NetFault, Stage};

const SIZE: usize = 25_000_000;
const ZEROS: &[u8] = &[0; 64 << 10];
const IO_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) fn webpki_config() -> Result<ClientConfig, NetFault> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[expect(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let builder = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|_| NetFault::Tls)?;
    Ok(builder.with_root_certificates(roots).with_no_client_auth())
}

struct Socket<'a> {
    stream: TcpStream,
    window: Window<'a>,
}

impl Socket<'_> {
    fn check(&self) -> io::Result<()> {
        if self.window.active() { Ok(()) } else { Err(io::ErrorKind::TimedOut.into()) }
    }

    fn retry(&mut self, mut operation: impl FnMut(&mut TcpStream) -> io::Result<usize>) -> io::Result<usize> {
        self.check()?;
        loop {
            let result = operation(&mut self.stream);
            self.check()?;
            match result {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
                _ => return result,
            }
        }
    }
}

impl Read for Socket<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.retry(|stream| stream.read(buf))
    }
}

impl Write for Socket<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.retry(|stream| stream.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.check()
    }
}

fn fault(error: io::Error) -> NetFault {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => NetFault::Timeout,
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => NetFault::Http,
        _ => NetFault::Connect,
    }
}

fn response(reader: &mut impl BufRead) -> io::Result<(usize, bool)> {
    let mut headers = reader.take(16 << 10);
    let mut line = Vec::new();
    headers.read_until(b'\n', &mut line)?;
    if !line.starts_with(b"HTTP/1.1 200 ") || !line.ends_with(b"\r\n") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut length = None;
    let mut close = false;
    loop {
        line.clear();
        headers.read_until(b'\n', &mut line)?;
        let field = line.strip_suffix(b"\r\n").ok_or(io::ErrorKind::InvalidData)?;
        if field.is_empty() {
            return length.map(|n| (n, close)).ok_or_else(|| io::ErrorKind::InvalidData.into());
        }
        let colon = field.iter().position(|b| *b == b':').ok_or(io::ErrorKind::InvalidData)?;
        let name = &field[..colon];
        if name.eq_ignore_ascii_case(b"transfer-encoding") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if name.eq_ignore_ascii_case(b"connection") {
            close |= field[colon + 1..]
                .split(|b| *b == b',')
                .any(|value| value.trim_ascii().eq_ignore_ascii_case(b"close"));
        }
        if name.eq_ignore_ascii_case(b"content-length") {
            let value = field[colon + 1..].trim_ascii();
            if length.is_some() || !value.iter().all(u8::is_ascii_digit) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            length = Some(str::from_utf8(value).ok().and_then(|n| n.parse().ok()).ok_or(io::ErrorKind::InvalidData)?);
        }
    }
}

fn exchange(stream: impl Read + Write, host: &str, stage: Stage, window: Window, warmup: Duration) -> Result<(u64, bool), NetFault> {
    let upload = stage == Stage::NetUp;
    let request = if upload {
        format!("POST /__up HTTP/1.1\r\nContent-Length: {SIZE}\r\n")
    } else {
        format!("GET /__down?bytes={SIZE} HTTP/1.1\r\n")
    };
    let request = format!("{request}Host: {host}\r\nConnection: keep-alive\r\n\r\n");
    let mut reader = BufReader::new(stream);
    let mut buffer = [0; 64 << 10];
    let mut bytes = 0;
    let start = window.start + warmup;
    let mut completed = 0;
    let count = |n: usize| {
        let now = Instant::now();
        if now >= start && now < window.end { n as u64 } else { 0 }
    };
    let result = (|| -> io::Result<bool> {
        while window.active() {
            let writer = reader.get_mut();
            writer.write_all(request.as_bytes())?;
            if upload {
                let mut left = SIZE;
                while left > 0 {
                    let n = writer.write(&ZEROS[..left.min(ZEROS.len())])?;
                    if n == 0 {
                        return Err(io::ErrorKind::WriteZero.into());
                    }
                    left -= n;
                    bytes += count(n);
                }
            }
            writer.flush()?;
            let (mut left, close) = response(&mut reader)?;
            while left > 0 {
                let len = left.min(buffer.len());
                let n = reader.read(&mut buffer[..len])?;
                if n == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                left -= n;
                if !upload {
                    bytes += count(n);
                }
            }
            completed = bytes;
            if close {
                return Ok(true);
            }
        }
        Ok(false)
    })();
    match result.map_err(fault) {
        Err(NetFault::Timeout) if !window.active() => Ok((bytes, false)),
        Err(_) if completed > 0 => Ok((completed, false)),
        Err(e) => Err(e),
        Ok(reconnect) => Ok((bytes, reconnect)),
    }
}

pub(super) fn transfer(
    stream: TcpStream,
    host: &str,
    config: Option<Arc<ClientConfig>>,
    stage: Stage,
    window: Window,
    warmup: Duration,
) -> Result<(u64, bool), NetFault> {
    stream.set_read_timeout(Some(IO_TIMEOUT)).map_err(fault)?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(fault)?;
    let mut socket = Socket { stream, window };
    let Some(config) = config else {
        return exchange(socket, host, stage, window, warmup);
    };
    let name = host.to_owned().try_into().map_err(|_| NetFault::Tls)?;
    let mut conn = ClientConnection::new(config, name).map_err(|_| NetFault::Tls)?;
    conn.complete_io(&mut socket).map_err(|e| match fault(e) {
        NetFault::Timeout => NetFault::Timeout,
        _ => NetFault::Tls,
    })?;
    exchange(Stream::new(&mut conn, &mut socket), host, stage, window, warmup)
}
