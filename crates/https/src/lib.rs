//! One request per connection. Plain HTTP is restricted to a fixed loopback socket.
//! Bound the entire exchange, including name resolution and slow partial reads. A client made with `idle` starts the
//! time again whenever data arrives, so a large download may take as long as it needs but not fall silent. A deadline
//! given with the request still ends it.
//! A status-specific limit of None returns only the status, ignoring headers and body.
//! Stream only successful GET bodies. Keep headers on redirects without consuming the body.
//! Limit each chunk line separately from the header, trailer and decoded body budgets.

use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

const HEAD: usize = 32 * 1024;
const BODY: usize = 1536 * 1024;

#[derive(Clone, Copy)]
pub struct Limits {
    pub request: usize,
    pub response: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        request: 1024 * 1024,
        response: BODY,
    };
}

pub enum Method {
    Get,
    Head,
    Post,
    Delete,
}

pub struct Request<'a> {
    pub method: Method,
    pub url: &'a str,
    pub headers: &'a [(&'a str, &'a str)],
    pub body: &'a [u8],
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum HttpError {
    Connect,
    Tls,
    Timeout,
    TooLarge,
    Format,
}

impl From<io::Error> for HttpError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => HttpError::Timeout,
            io::ErrorKind::InvalidData => HttpError::Tls,
            io::ErrorKind::UnexpectedEof => HttpError::Format,
            _ => HttpError::Connect,
        }
    }
}

enum Transport {
    Tls(Arc<ClientConfig>),
    Local(u16),
}

pub struct Client {
    cancel: Option<Arc<Cancel>>,
    transport: Transport,
    timeout: Duration,
    idle: bool,
}

#[derive(Default)]
pub struct Cancel(Mutex<(bool, Option<TcpStream>)>);

type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> io::Result<()>;

impl Cancel {
    pub fn is_aborted(&self) -> bool {
        self.0.lock().unwrap().0
    }

    pub fn abort(&self) {
        let mut state = self.0.lock().unwrap();
        state.0 = true;
        if let Some(stream) = state.1.take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

struct Socket {
    stream: TcpStream,
    end: Instant,
    idle: Option<Duration>,
    deadline: Option<Instant>,
}

fn remaining(end: Instant) -> io::Result<Duration> {
    end.checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(io::ErrorKind::TimedOut.into())
}

impl Read for Socket {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(remaining(self.end)?))?;
        let read = self.stream.read(b)?;
        if let Some(idle) = self.idle {
            let end = Instant::now() + idle;
            self.end = self.deadline.map_or(end, |deadline| deadline.min(end));
        }
        Ok(read)
    }
}

impl Write for Socket {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(remaining(self.end)?))?;
        self.stream.write(b)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn connect(host: &str, port: u16, end: Instant) -> Result<TcpStream, HttpError> {
    let (tx, rx) = mpsc::sync_channel(1);
    let host = host.to_owned();
    std::thread::Builder::new().spawn(move || {
        let _ = tx.send((host, port).to_socket_addrs());
    })?;
    let mut last = HttpError::Connect;
    for addr in rx.recv_timeout(remaining(end)?).map_err(|_| HttpError::Timeout)?? {
        match TcpStream::connect_timeout(&addr, remaining(end)?) {
            Ok(s) => return Ok(s),
            Err(e) => last = e.into(),
        }
    }
    Err(last)
}

impl Client {
    pub fn new(roots: RootCertStore, timeout: Duration) -> Self {
        #[expect(deprecated)]
        let config = ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
        Self {
            cancel: None,
            transport: Transport::Tls(Arc::new(config)),
            timeout,
            idle: false,
        }
    }

    pub fn plain_local(port: u16) -> Self {
        Self {
            cancel: None,
            transport: Transport::Local(port),
            timeout: Duration::from_secs(5),
            idle: false,
        }
    }

    pub fn idle(mut self) -> Self {
        self.idle = true;
        self
    }

    pub fn cancellable(mut self, cancel: Arc<Cancel>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    fn attach(&self, stream: TcpStream, end: Instant, deadline: Option<Instant>, cancel: Option<&Cancel>) -> Result<Socket, HttpError> {
        if let Some(cancel) = cancel {
            let mut state = cancel.0.lock().unwrap();
            if state.0 {
                return Err(HttpError::Connect);
            }
            state.1 = Some(stream.try_clone()?);
        }
        Ok(Socket {
            stream,
            end,
            idle: self.idle.then_some(self.timeout),
            deadline,
        })
    }

    pub fn request(&self, req: Request<'_>) -> Result<Response, HttpError> {
        self.request_until(req, Instant::now() + self.timeout)
    }

    pub fn request_until(&self, req: Request<'_>, deadline: Instant) -> Result<Response, HttpError> {
        self.request_until_with(req, deadline, Limits::DEFAULT)
    }

    pub fn request_until_with(&self, req: Request<'_>, deadline: Instant, limits: Limits) -> Result<Response, HttpError> {
        self.request_until_by_status(req, deadline, limits.request, |_| Some(limits.response))
    }

    pub fn request_until_by_status(
        &self,
        req: Request<'_>,
        deadline: Instant,
        request_limit: usize,
        response_limit: impl FnOnce(u16) -> Option<usize>,
    ) -> Result<Response, HttpError> {
        self.exchange(req, Some(deadline), request_limit, response_limit, self.cancel.as_deref(), None)
    }

    pub fn get_into(&self, url: &str, limit: usize, cancel: &Cancel, mut write: impl FnMut(&[u8]) -> io::Result<()>) -> Result<Response, HttpError> {
        let req = Request {
            method: Method::Get,
            url,
            headers: &[],
            body: &[],
        };
        self.exchange(req, None, 0, |_| Some(limit), Some(cancel), Some(&mut write))
    }

    fn exchange(
        &self,
        req: Request<'_>,
        deadline: Option<Instant>,
        request_limit: usize,
        response_limit: impl FnOnce(u16) -> Option<usize>,
        cancel: Option<&Cancel>,
        sink: Option<Sink<'_>>,
    ) -> Result<Response, HttpError> {
        let end = Instant::now() + self.timeout;
        let end = deadline.map_or(end, |deadline| deadline.min(end));
        if !req.url.bytes().all(|b| b.is_ascii_graphic()) || req.url.contains(['#', '\\']) {
            return Err(HttpError::Format);
        }
        let prefix = match self.transport {
            Transport::Tls(_) => "https://",
            Transport::Local(_) => "http://",
        };
        let url = req.url.strip_prefix(prefix).ok_or(HttpError::Format)?;
        let (authority, path) = url.split_at(url.find('/').unwrap_or(url.len()));
        let method = match req.method {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Delete => "DELETE",
        };
        let mut host = authority;
        let mut head = format!("{method} {} HTTP/1.1\r\n", if path.is_empty() { "/" } else { path });
        for &(k, v) in req.headers {
            if !token(k)
                || v.bytes().any(|b| b.is_ascii_control())
                || matches!(k.to_ascii_lowercase().as_str(), "connection" | "transfer-encoding" | "content-length")
            {
                return Err(HttpError::Format);
            }
            if k.eq_ignore_ascii_case("host") {
                if !matches!(self.transport, Transport::Local(_)) {
                    return Err(HttpError::Format);
                }
                host = v;
            } else {
                head.push_str(&format!("{k}: {v}\r\n"))
            }
        }
        head.push_str(&format!("Host: {host}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", req.body.len()));
        if req.body.len() > request_limit || head.len() > HEAD {
            return Err(HttpError::TooLarge);
        }
        let exchange = |mut stream: Box<dyn Stream>| {
            stream.write_all(head.as_bytes())?;
            stream.write_all(req.body)?;
            stream.flush()?;
            response(BufReader::new(stream), matches!(req.method, Method::Head), response_limit, sink)
        };
        match &self.transport {
            Transport::Local(port) => {
                let (name, explicit) = authority.split_once(':').map_or((authority, None), |(name, p)| (name, Some(p)));
                if !matches!(name, "127.0.0.1" | "localhost") || explicit.is_some_and(|p| p.parse() != Ok(*port)) {
                    return Err(HttpError::Format);
                }
                let stream = TcpStream::connect_timeout(&([127, 0, 0, 1], *port).into(), remaining(end)?)?;
                exchange(Box::new(self.attach(stream, end, deadline, cancel)?))
            }
            Transport::Tls(config) => {
                let (name, port) = match authority.split_once(':') {
                    Some((h, p)) => (h, p.parse().map_err(|_| HttpError::Format)?),
                    None => (authority, 443),
                };
                let server = ServerName::try_from(name.to_owned()).map_err(|_| HttpError::Format)?;
                let session = ClientConnection::new(config.clone(), server).map_err(|_| HttpError::Tls)?;
                exchange(Box::new(StreamOwned::new(
                    session,
                    self.attach(connect(name, port, end)?, end, deadline, cancel)?,
                )))
            }
        }
    }
}

trait Stream: Read + Write {}

impl<T: Read + Write> Stream for T {}

fn token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn line(reader: &mut impl BufRead, left: &mut usize) -> Result<String, HttpError> {
    let mut bytes = Vec::new();
    let n = reader.take(*left as u64 + 1).read_until(b'\n', &mut bytes)?;
    *left = left.checked_sub(n).ok_or(HttpError::TooLarge)?;
    let s = std::str::from_utf8(&bytes).map_err(|_| HttpError::Format)?;
    Ok(s.strip_suffix("\r\n").ok_or(HttpError::Format)?.into())
}

fn response(
    mut reader: impl BufRead,
    head: bool,
    response_limit: impl FnOnce(u16) -> Option<usize>,
    mut sink: Option<Sink<'_>>,
) -> Result<Response, HttpError> {
    let mut left = HEAD;
    let first = line(&mut reader, &mut left)?;
    let mut parts = first.split(' ');
    if !matches!(parts.next(), Some("HTTP/1.1" | "HTTP/1.0")) {
        return Err(HttpError::Format);
    }
    let status = parts.next().ok_or(HttpError::Format)?.parse().map_err(|_| HttpError::Format)?;
    let Some(limit) = response_limit(status) else {
        return Ok(Response {
            status,
            headers: vec![],
            body: vec![],
        });
    };
    let mut headers = vec![];
    let mut len = None;
    let mut chunks = false;
    loop {
        let h = line(&mut reader, &mut left)?;
        if h.is_empty() {
            break;
        }
        let (key, value) = h.split_once(':').ok_or(HttpError::Format)?;
        let key = key.to_ascii_lowercase();
        let value = value.trim();
        if !token(&key) || value.bytes().any(|b| b.is_ascii_control()) {
            return Err(HttpError::Format);
        }
        match key.as_str() {
            "content-length" if len.is_none() && !chunks => len = Some(value.parse::<usize>().map_err(|_| HttpError::Format)?),
            "transfer-encoding" if len.is_none() && !chunks && value.eq_ignore_ascii_case("chunked") => chunks = true,
            "transfer-encoding" | "content-length" => return Err(HttpError::Format),
            _ => (),
        }
        headers.push((key, value.into()));
    }
    let mut body = vec![];
    if !head && !matches!(status, 204 | 304) && (sink.is_none() || status == 200) {
        let mut remaining = limit;
        loop {
            let size = if chunks {
                let mut chunk_line = HEAD;
                let l = line(&mut reader, &mut chunk_line)?;
                let n = usize::from_str_radix(l.split(';').next().ok_or(HttpError::Format)?, 16).map_err(|_| HttpError::Format)?;
                if n == 0 {
                    let mut trailers = HEAD;
                    while !line(&mut reader, &mut trailers)?.is_empty() {}
                    break;
                }
                n
            } else {
                len.ok_or(HttpError::Format)?
            };
            remaining = remaining.checked_sub(size).ok_or(HttpError::TooLarge)?;
            if let Some(write) = &mut sink {
                let mut left = size;
                while left > 0 {
                    let bytes = reader.fill_buf()?;
                    if bytes.is_empty() {
                        return Err(HttpError::Format);
                    }
                    let n = left.min(bytes.len());
                    write(&bytes[..n])?;
                    reader.consume(n);
                    left -= n;
                }
            } else {
                let start = body.len();
                body.resize(start + size, 0);
                reader.read_exact(&mut body[start..])?;
            }
            if !chunks {
                break;
            }
            let mut end = [0; 2];
            reader.read_exact(&mut end)?;
            if end != *b"\r\n" {
                return Err(HttpError::Format);
            }
        }
    }
    Ok(Response { status, headers, body })
}

#[cfg(test)]
mod server;

#[cfg(test)]
mod tests {
    use super::HttpError::{Format, Timeout, TooLarge};
    use super::*;

    #[test]
    fn streamed_get_bounds_chunked_body_and_uses_fixed_loopback_port() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = Client::plain_local(port);
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let mut reader = BufReader::new(listener.accept().unwrap().0);
                let mut left = HEAD;
                while !line(&mut reader, &mut left).unwrap().is_empty() {}
                reader
                    .get_mut()
                    .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1\r\nc\r\n0\r\n\r\n")
                    .unwrap();
            }
        });
        let cancel = Cancel::default();
        for url in ["http://localhost:0/", "http://127.0.0.1.example/", "http://localhost@example/"] {
            assert!(matches!(client.get_into(url, 3, &cancel, |_| Ok(())), Err(Format)));
        }
        for (host, limit) in [("localhost", 3), ("127.0.0.1", 2)] {
            let mut data = Vec::new();
            let result = client.get_into(&format!("http://{host}:{port}/"), limit, &cancel, |chunk| data.write_all(chunk));
            if limit == 3 {
                assert!(result.unwrap().body.is_empty());
                assert_eq!(data, b"abc");
            } else {
                assert!(matches!(result, Err(TooLarge)));
                assert_eq!(data, b"ab");
            }
        }
        server.join().unwrap();
    }

    #[test]
    fn a_deadline_ends_a_download_that_keeps_trickling() {
        let step = Duration::from_millis(50);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = Client::plain_local(listener.local_addr().unwrap().port()).idle();
        let server = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 40\r\n\r\n").unwrap();
            while stream.write_all(b"x").is_ok() {
                std::thread::sleep(step);
            }
        });
        let req = Request {
            method: Method::Get,
            url: "http://127.0.0.1/",
            headers: &[],
            body: &[],
        };
        let reply = client.request_until(req, Instant::now() + step * 8);
        assert_eq!(reply.map(|reply| reply.status), Err(Timeout));
        server.join().unwrap();
    }

    #[test]
    fn a_slow_download_ends_only_when_the_server_falls_silent() {
        let step = Duration::from_millis(100);
        for (idle, silent, expected) in [(false, false, Err(Timeout)), (true, false, Ok(8)), (true, true, Err(Timeout))] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut client = Client::plain_local(listener.local_addr().unwrap().port());
            client.timeout = step * 4;
            if idle {
                client = client.idle();
            }
            let server = std::thread::spawn(move || {
                let mut reader = BufReader::new(listener.accept().unwrap().0);
                let mut left = HEAD;
                while !line(&mut reader, &mut left).unwrap().is_empty() {}
                let stream = reader.get_mut();
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\n\r\n").unwrap();
                for _ in 0..if silent { 1 } else { 8 } {
                    std::thread::sleep(step);
                    if stream.write_all(b"x").is_err() {
                        return;
                    }
                }
                let _ = stream.read(&mut [0]);
            });
            let mut size = 0;
            let result = client.get_into("http://127.0.0.1/", 8, &Cancel::default(), |chunk| {
                size += chunk.len();
                Ok(())
            });
            assert_eq!(result.map(|_| size), expected, "{idle} {silent}");
            server.join().unwrap();
        }
    }

    #[test]
    fn request_limits_are_per_call() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = Client::plain_local(listener.local_addr().unwrap().port());
        let size = 1024 * 1024 + 1;
        let server = std::thread::spawn(move || {
            let mut reader = BufReader::new(listener.accept().unwrap().0);
            let mut left = HEAD;
            while !line(&mut reader, &mut left).unwrap().is_empty() {}
            reader.read_exact(&mut vec![0; size]).unwrap();
            write!(reader.get_mut(), "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", BODY + 1).unwrap();
            reader.get_mut().write_all(&vec![1; BODY + 1]).unwrap();
        });
        let body = vec![0; size];
        let req = || Request {
            method: Method::Post,
            url: "http://127.0.0.1/",
            headers: &[],
            body: &body,
        };
        assert!(matches!(client.request(req()), Err(TooLarge)));
        let limits = Limits {
            request: 64 << 20,
            response: 64 << 20,
        };
        let reply = client.request_until_with(req(), Instant::now() + Duration::from_secs(5), limits).unwrap();
        assert_eq!(reply.body.len(), BODY + 1);
        server.join().unwrap();
        assert!(matches!(client.request(req()), Err(TooLarge)));
    }

    fn get(reply: &'static str) -> Result<Response, HttpError> {
        let (base, roots) = server::serve(1, move |_, _, _| {
            if reply.is_empty() {
                std::thread::sleep(Duration::from_secs(1));
            }
            reply.into()
        });
        Client::new(roots, Duration::from_millis(400)).request(Request {
            method: Method::Get,
            url: &format!("{base}/"),
            headers: &[],
            body: &[],
        })
    }
    #[test]
    fn bounded_https() {
        assert_eq!(get("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc").unwrap().body, b"abc");
        assert_eq!(
            get("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1\r\nc\r\n0\r\n\r\n")
                .unwrap()
                .body,
            b"abc"
        );
        assert_eq!(
            get("HTTP/1.1 301 Moved\r\nLocation: https://invalid/\r\nContent-Length: 0\r\n\r\n")
                .unwrap()
                .status,
            301
        );
        assert!(matches!(get("HTTP/1.1 200 OK\r\nContent-Length: 99999999\r\n\r\n"), Err(HttpError::TooLarge)));
        assert!(matches!(
            get("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFF\r\n"),
            Err(HttpError::TooLarge)
        ));
        assert!(matches!(get(""), Err(HttpError::Timeout)));
    }

    #[test]
    fn cloud_response_chunk_framing_is_bounded_separately() {
        fn chunks(size: usize) -> Result<usize, HttpError> {
            let mut input = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
            for _ in 0..size / 4096 {
                input.extend_from_slice(b"1000\r\n");
                input.extend_from_slice(&[7; 4096]);
                input.extend_from_slice(b"\r\n");
            }
            if !size.is_multiple_of(4096) {
                input.extend_from_slice(b"1\r\na\r\n");
            }
            input.extend_from_slice(b"0\r\nTest: ok\r\n\r\n");
            response(&input[..], false, |_| Some(64 << 20), None).map(|r| r.body.len())
        }
        assert_eq!(chunks(16 << 20), Ok(16 << 20));
        assert_eq!(chunks(64 << 20), Ok(64 << 20));
        assert_eq!(chunks((64 << 20) + 1), Err(TooLarge));
    }
}
