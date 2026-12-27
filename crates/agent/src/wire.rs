//! Requests and replies on a connection, the same on every system. The stream needs Read, Write and both timeouts.
//!
//! A request line and body share a deadline. Preserve pipelined bytes. Framing failures end the
//! connection. Apply a single write deadline to each header and body.
//!
//! Charge fixed rejection messages, including newlines, to one process-wide budget. Never include
//! headers, bodies or peer-controlled strings.

use std::io::{self, ErrorKind, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rokan_collect::manage::ManageError;
use rokan_collect::{Head, PROTOCOL, REPLY_LIMIT, REQUEST_LIMIT, Request, Status, Unknown, encode_history, encode_status};
use rokan_host::{Late, Limited};

use crate::{Limits, Ring, STEP, Stream, VERSION, log, now, remaining};

pub(crate) const CONNECTIONS: usize = 12;
pub(crate) const ROUTES: usize = 4;
pub(crate) const ACCEPT_PAUSE: Duration = Duration::from_secs(1);
pub(crate) static REJECTION_BYTES: Mutex<usize> = Mutex::new(0);

pub(crate) struct Place(Arc<Mutex<usize>>);

impl Place {
    pub(crate) fn take(count: &Arc<Mutex<usize>>, limit: usize) -> Option<Self> {
        let mut used = lock(count);
        if *used >= limit {
            return None;
        }
        *used += 1;
        Some(Self(count.clone()))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *lock(&self.0) -= 1;
    }
}

pub(crate) fn disks(query: &Arc<Limited<Vec<u8>>>, limit: Duration) -> Result<Vec<u8>, &'static str> {
    query.ask(limit).map_err(|late| match late {
        Late::Unstarted(error) => {
            log(format_args!("rokan-agent: disks: {error}"));
            "busy"
        }
        Late::Timeout => "timeout",
        Late::Stuck => "unavailable",
    })
}

pub(crate) fn reject(reason: &'static str) {
    const PREFIX: &str = "rokan-agent: rejected: ";
    let mut bytes = lock(&REJECTION_BYTES);
    if *bytes > crate::LOG_LIMIT {
        return;
    }
    *bytes += PREFIX.len() + reason.len() + 1;
    if *bytes > crate::LOG_LIMIT {
        log(format_args!("rokan-agent: rejection log limit reached"));
    } else {
        log(format_args!("{PREFIX}{reason}"));
    }
}

pub(crate) fn next_request(stream: &mut Stream, pending: &mut Vec<u8>, limits: &Limits, until: Option<Instant>) -> Option<Result<Request, Unknown>> {
    let cap = |time: Instant| until.map_or(time, |end| end.min(time));
    let idle = cap(Instant::now() + limits.idle);
    let mut deadline = (!pending.is_empty()).then(|| cap(Instant::now() + limits.line));
    let line = loop {
        if let Some(line) = take_line(pending) {
            break line;
        }
        stream.set_read_timeout(Some(remaining(deadline.unwrap_or(idle))?)).ok()?;
        match fill(stream, pending) {
            Ok(0) => return None,
            Ok(_) => {
                deadline.get_or_insert_with(|| cap(Instant::now() + limits.line));
            }
            Err(error) if retry(&error) => {}
            Err(_) => return None,
        }
    };
    let mut complete = true;
    let request = Request::parse(&line, |body| {
        let n = body.len().min(pending.len());
        body[..n].copy_from_slice(&pending[..n]);
        pending.drain(..n);
        complete = read_body(stream, &mut body[n..], deadline?).is_some();
        complete.then_some(())
    });
    match request {
        Some(Err(Unknown)) => reject("unknown request"),
        None if complete => {
            reject("invalid request");
            send(stream, &[b"error request\n"], limits.reply);
        }
        _ => {}
    }
    request
}

fn read_body(stream: &mut Stream, mut rest: &mut [u8], deadline: Instant) -> Option<()> {
    while !rest.is_empty() {
        stream.set_read_timeout(Some(remaining(deadline)?)).ok()?;
        match stream.read(rest) {
            Ok(0) => return None,
            Ok(read) => rest = &mut rest[read..],
            Err(error) if retry(&error) => {}
            Err(_) => return None,
        }
    }
    Some(())
}

fn retry(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted)
}

pub(crate) fn take_line(pending: &mut Vec<u8>) -> Option<Vec<u8>> {
    if let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
        return Some(pending.drain(..=end).collect());
    }
    (pending.len() >= REQUEST_LIMIT).then(|| std::mem::take(pending))
}

pub(crate) fn fill(source: &mut impl Read, pending: &mut Vec<u8>) -> io::Result<usize> {
    let mut chunk = [0; REQUEST_LIMIT];
    let read = source.read(&mut chunk[..REQUEST_LIMIT - pending.len()])?;
    pending.extend_from_slice(&chunk[..read]);
    Ok(read)
}

pub(crate) fn send(stream: &mut Stream, parts: &[&[u8]], limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    for &part in parts {
        let mut part = part;
        while !part.is_empty() {
            let Some(left) = remaining(deadline) else { return false };
            if stream.set_write_timeout(Some(left)).is_err() {
                return false;
            }
            match stream.write(part) {
                Ok(0) => return false,
                Ok(written) => part = &part[written..],
                Err(error) if retry(&error) => {}
                Err(_) => return false,
            }
        }
    }
    true
}

pub(crate) fn answer(stream: &mut Stream, result: Result<Vec<u8>, &str>, limit: Duration) -> bool {
    let (head, body) = match result {
        Ok(body) if body.len() > REPLY_LIMIT => (Head::Error("unavailable".to_owned()), Vec::new()),
        Ok(body) => (Head::Ok(body.len()), body),
        Err(word) => (Head::Error(word.to_owned()), Vec::new()),
    };
    send(stream, &[head.line().as_bytes(), &body], limit)
}

pub(crate) fn status(ring: &Ring) -> Vec<u8> {
    encode_status(&Status {
        protocol: PROTOCOL,
        version: VERSION.to_owned(),
        now: now(),
        epoch: ring.epoch(),
        step: STEP,
    })
    .into_bytes()
}

pub(crate) fn history(ring: &Ring, after: u64) -> Result<Vec<u8>, &'static str> {
    ring.read(after, now).map_or_else(
        |error| {
            log(format_args!("rokan-agent: history: {error}"));
            Err("unavailable")
        },
        |(now, snapshot)| Ok(encode_history(now, snapshot.epoch, &snapshot.points).into_bytes()),
    )
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn file_error(error: io::Error) -> ManageError {
    match error.kind() {
        ErrorKind::NotFound => ManageError::NotFound,
        _ => ManageError::Failed { message: error.to_string() },
    }
}
