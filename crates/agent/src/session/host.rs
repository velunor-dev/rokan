//! One poll loop owns a kept session's PTY, clients and replay buffers. Timestamp readiness
//! after poll and ignore descriptors with no requested events to avoid spinning on hangups.
//!
//! A parallel test's fork can keep the socketpair peer open until exec, delaying EOF beyond the last replay frame.
//!
//! Check peer uid before HELLO. A pipelined SIZE over the client limit can close before HELLO.
//! The first valid SIZE selects its sender's last RUN. Recheck input capacity per frame,
//! including pipelined INPUT after SIZE. Keep pending clients readable so END bypasses PTY
//! backpressure. Ignore END from a fully closed sender, but answer a half-close.
//!
//! Replay restarts on ring overrun. Main history stops during alternate output, so restore the
//! size at the queue boundary separately. Number resizes even at identical offsets since a
//! round trip resets the scroll region. A lost alternate entry needs a temporary one-row change
//! because SIGWINCH alone may not repaint ncurses. Live clients share input and size without
//! resize notices. Each answers terminal queries independently, and detached queries go
//! unanswered. Socket progress is local, so a trickle can repeatedly block the PTY.
//! Reconnecting starts a fresh replay. Clients cannot resume from an offset.
//!
//! During END keep the zombie shell's pid reserved with WNOWAIT until a complete scan finds no
//! live members. Never confirm EXIT on an incomplete scan, including a full macOS pid buffer.
//! A member this user may not signal (a server started with sudo) is passed over: it stays, as after a natural exit.
//! So is a process whose stat file /proc refuses, as it does for those of others when mounted with hidepid=1.
//! A shell that became a process of another user cannot be ended, only left: `exec sudo -i` does that where sudo runs
//! the command in its own place, without a PTY or a PAM session. Otherwise sudo stays, and this user may signal it.
//! Natural exit leaves background jobs alone and releases the pid before a late END. Pids can
//! also change between a check and a signal. A pipeline leader can exit before its group. Never
//! block retirement on the directory lock since end-all holds it while awaiting EXIT.
//!
//! `unsafe` here, and what each relies on:
//! - `poll` on a vector of `pollfd` whose length is passed with it, or on one local `pollfd`.
//! - The SIGCHLD handler calls only `write` on a descriptor read from an atomic (stored before the
//!   handler is installed and kept open for the holder's life), saving and restoring `errno`.
//! - `openpty` with valid out-pointers and null name, termios and size; `pipe2` or `pipe` with a two-element
//!   array; each returned descriptor is owned exactly once (`OwnedFd::from_raw_fd`).
//! - On macOS, `tcgetpgrp` uses the owned PTY master. libproc receives byte sizes for the pid
//!   buffers and short BSD info, read only after checking the count or exact structure size.
//! - `fcntl` and `ioctl` (`TIOCSWINSZ`, `TIOCGPGRP`, `TIOCSCTTY`) on descriptors the holder owns,
//!   with pointers to live locals; `flock` on the kept lock descriptor; `kill` on process ids read
//!   from the session scan or the foreground group (negated only when positive); `waitpid` on the shell's or
//!   the child's pid with a local status; `waitid` on the shell's pid with a zeroed local
//!   `siginfo_t`, read only when it names that pid.
//! - `sigfillset`, `sigemptyset`, `sigaddset` and `sigprocmask` on local `sigset_t`s.
//! - `fork` in `start` and in `spawn`: both callers are single-threaded (`session host` and the
//!   holder start no thread), so the children may run ordinary code; the shell's child calls only
//!   `setsid`, `ioctl`, `dup2`, `close`, `signal`, `sigemptyset`, `sigprocmask`, `umask`, `chdir`,
//!   `execve` and `_exit` with pointers built before the fork, which outlive the `execve`. `_exit` ends the
//!   children without running the parent's destructors twice.
//! - `signal`, `dup2`, `setsid`, `umask` and `getuid` take no pointers.
//!
//! The holder's own files need umask 077. The shell gets the umask the holder was started with.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::mem;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

use rokan_collect::session::{self as wire, Decoder, Hello, LIMIT};

use super::buffer::Buffer;
use super::modes::Screen;

pub(super) const QUEUE: usize = 1 << 20;
pub(super) const HISTORY: usize = 4 << 20;
const SPACING: u64 = 64 << 10;
const WINDOW: u64 = 128 << 10;
const STALL: Duration = Duration::from_secs(5);
const REPAINT: Duration = Duration::from_millis(100);
const START_WAIT: Duration = Duration::from_secs(30);
const HANDSHAKE: Duration = Duration::from_secs(10);
const KILL_WAIT: Duration = Duration::from_secs(5);
const DRAIN: Duration = Duration::from_millis(500);
const DRAIN_BYTES: usize = 64 << 10;
const LINGER: Duration = Duration::from_secs(5);
const CLIENTS: usize = 8;
const PENDING: usize = 8;
const INPUT_LIMIT: usize = 1 << 20;
const MAX_SIZE: u16 = 4096;
const SIZES: usize = 64;
const READ: usize = 64 << 10;
const CHUNK: usize = 16 << 10;
const CHECK: Duration = Duration::from_millis(100);
const WRITES: usize = 16;
const ACCEPTS: usize = 16;

pub(super) trait Ops {
    fn spawn(&mut self, run: Option<&[u8]>, cols: u16, rows: u16) -> io::Result<()>;
    fn resize(&mut self, cols: u16, rows: u16);
    fn winch(&mut self);
    fn signal(&mut self, signal: libc::c_int) -> Option<usize>;
    fn status(&mut self) -> Option<i32>;
    fn reap(&mut self) -> Option<i32>;
    fn peer(&self, stream: &UnixStream) -> Option<u32>;
    fn retire(&mut self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Size {
    history: u64,
    queue: u64,
    cols: u16,
    rows: u16,
    record: u64,
}

struct Replay {
    at: u64,
    until: u64,
    split: u64,
    tail: Vec<u8>,
}

struct Connection {
    stream: UnixStream,
    decoder: Decoder,
    out: Vec<u8>,
    written: usize,
    since: Instant,
    progress: Instant,
    run: Option<Vec<u8>>,
    held: Option<Vec<u8>>,
    started: bool,
    ended: bool,
    shut: bool,
    exited: bool,
    gone: bool,
    position: u64,
    until: Option<u64>,
    replay: Option<Replay>,
    sized: u64,
    size: (u16, u16),
}

impl Connection {
    fn new(stream: UnixStream, now: Instant) -> Connection {
        Connection {
            stream,
            decoder: Decoder::default(),
            out: Vec::new(),
            written: 0,
            since: now,
            progress: now,
            run: None,
            held: None,
            started: false,
            ended: false,
            shut: false,
            exited: false,
            gone: false,
            position: 0,
            until: None,
            replay: None,
            sized: 0,
            size: (0, 0),
        }
    }
}

struct Ending {
    since: Instant,
    checked: Instant,
    killed: bool,
    done: bool,
}

pub(super) struct Holder<O> {
    ops: O,
    pty: File,
    listener: Option<UnixListener>,
    signals: Option<File>,
    uid: u32,
    created: u64,
    born: Instant,
    now: Instant,
    queue: Buffer,
    history: Buffer,
    screen: Screen,
    sizes: VecDeque<Size>,
    records: u64,
    connections: Vec<Connection>,
    input: VecDeque<u8>,
    chunk: Vec<u8>,
    size: Option<(u16, u16)>,
    restore: Option<Instant>,
    open: bool,
    reaped: Option<i32>,
    kept: bool,
    ending: Option<Ending>,
    drain: Option<(Instant, usize)>,
    exit: Option<i32>,
    settled: Instant,
    retired: bool,
    retry: Option<Instant>,
    pause: Option<Instant>,
}

impl<O: Ops> Holder<O> {
    pub(super) fn new(ops: O, pty: File, listener: Option<UnixListener>, signals: Option<File>, uid: u32, rings: (usize, usize), now: Instant) -> Holder<O> {
        Holder {
            ops,
            pty,
            listener,
            signals,
            uid,
            created: crate::now(),
            born: now,
            now,
            queue: Buffer::new(rings.0),
            history: Buffer::new(rings.1),
            screen: Screen::new(SPACING),
            sizes: VecDeque::new(),
            records: 0,
            connections: Vec::new(),
            input: VecDeque::new(),
            chunk: vec![0; READ],
            size: None,
            restore: None,
            open: true,
            reaped: None,
            kept: false,
            ending: None,
            drain: None,
            exit: None,
            settled: now,
            retired: false,
            retry: None,
            pause: None,
        }
    }

    pub(super) fn turn(&mut self, clock: impl Fn() -> Instant, block: bool) -> io::Result<bool> {
        self.now = clock();
        self.tick();
        if self.finished() {
            return Ok(true);
        }
        let held = self.held();
        let read = self.open && self.exit.is_none() && held.is_none() && self.drain.is_none_or(|(_, taken)| taken < DRAIN_BYTES);
        let listen = self.pause.is_none_or(|at| at <= self.now);
        let mut fds = vec![
            watch(self.signals.as_ref().map(AsRawFd::as_raw_fd), libc::POLLIN),
            watch(self.listener.as_ref().filter(|_| listen).map(AsRawFd::as_raw_fd), libc::POLLIN),
            watch(
                Some(self.pty.as_raw_fd()),
                flag(read, libc::POLLIN) | flag(!self.input.is_empty(), libc::POLLOUT),
            ),
        ];
        for connection in &self.connections {
            let events = flag(self.readable(connection), libc::POLLIN) | flag(self.pending(connection), libc::POLLOUT);
            fds.push(watch(Some(connection.stream.as_raw_fd()), events));
        }
        let timeout = if block { self.timeout(held) } else { 0 };
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) } < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == ErrorKind::Interrupted { Ok(false) } else { Err(error) };
        }
        self.now = clock();
        if ready(&fds[0], libc::POLLIN) {
            self.wake();
        }
        if ready(&fds[2], libc::POLLIN) {
            self.read_output();
        }
        if ready(&fds[2], libc::POLLOUT) {
            self.write_input();
        }
        for (index, fd) in fds.iter().skip(3).enumerate() {
            if ready(fd, libc::POLLIN) && self.connections.get(index).is_some_and(|connection| self.readable(connection)) {
                self.read_connection(index);
            }
            if ready(fd, libc::POLLOUT) && self.connections.get(index).is_some_and(|connection| !connection.gone) {
                self.write_connection(index);
            }
        }
        for index in 0..self.connections.len() {
            self.resume(index);
        }
        self.connections.retain(|connection| !connection.gone);
        if ready(&fds[1], libc::POLLIN) {
            self.accept_some();
        }
        Ok(false)
    }

    pub(super) fn accept(&mut self, stream: UnixStream) {
        if self.ops.peer(&stream) != Some(self.uid) || stream.set_nonblocking(true).is_err() {
            return;
        }
        if self.connections.iter().filter(|connection| !connection.started).count() >= PENDING
            && let Some(oldest) = self.connections.iter().position(|connection| !connection.started)
        {
            self.connections.remove(oldest);
        }
        let attached = self.connections.iter().filter(|connection| connection.started).count() as u32;
        let hello = Hello {
            protocol: wire::PROTOCOL,
            created: self.created,
            attached,
        };
        let mut connection = Connection::new(stream, self.now);
        wire::encode(wire::HELLO, &hello.payload(), &mut connection.out);
        self.connections.push(connection);
    }

    fn accept_some(&mut self) {
        for _ in 0..ACCEPTS {
            let Some(listener) = &self.listener else {
                return;
            };
            match listener.accept() {
                Ok((stream, _)) => self.accept(stream),
                Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    self.pause = Some(self.now + CHECK);
                    return;
                }
            }
        }
    }

    fn readable(&self, connection: &Connection) -> bool {
        !connection.shut && connection.held.is_none() && (!connection.started || self.input.len() + LIMIT <= INPUT_LIMIT)
    }

    fn tick(&mut self) {
        let now = self.now;
        for connection in &mut self.connections {
            if !connection.started && !connection.ended && now.saturating_duration_since(connection.since) >= HANDSHAKE {
                connection.gone = true;
            }
        }
        if self.pause.is_some_and(|at| at <= now) {
            self.pause = None;
        }
        if self.restore.is_some_and(|at| at <= now) {
            self.restore = None;
            if let Some((cols, rows)) = self.size {
                self.ops.resize(cols, rows);
            }
        }
        self.ending_step();
        if self.exit.is_none() {
            let drained = self
                .drain
                .is_some_and(|(since, taken)| !self.open || taken >= DRAIN_BYTES || now.saturating_duration_since(since) >= DRAIN);
            let waited = self.size.is_none() && now.saturating_duration_since(self.born) >= START_WAIT;
            match self.reaped {
                Some(code) if drained => self.finish(code),
                None if waited => self.finish(0),
                _ => {}
            }
        }
        if self.exit.is_some() && self.ended() && !self.retired && self.retry.is_none_or(|at| at <= now) {
            if self.ops.retire() {
                self.retired = true;
                self.listener = None;
            } else {
                self.retry = Some(now + CHECK);
            }
        }
        self.connections.retain(|connection| !connection.gone);
    }

    fn ending_step(&mut self) {
        let now = self.now;
        let Some(ending) = &mut self.ending else {
            return;
        };
        let waited = now.saturating_duration_since(ending.since);
        let due = now.saturating_duration_since(ending.checked) >= CHECK || !ending.killed && waited >= KILL_WAIT;
        if ending.done || !due {
            return;
        }
        ending.checked = now;
        if waited >= KILL_WAIT {
            self.ops.signal(libc::SIGKILL);
            ending.killed = true;
        }
        if self.ops.signal(0) == Some(0) && self.reaped.is_some() {
            ending.done = true;
            self.settled = now;
            if mem::take(&mut self.kept) {
                self.ops.reap();
            }
        }
    }

    fn ended(&self) -> bool {
        self.ending.as_ref().is_none_or(|ending| ending.done)
    }

    fn finish(&mut self, code: i32) {
        self.exit = Some(code);
        self.settled = self.now;
        self.input.clear();
        for connection in &mut self.connections {
            if !connection.started && !connection.ended {
                connection.gone = true;
            }
        }
    }

    fn finished(&self) -> bool {
        self.exit.is_some()
            && self.retired
            && self.ended()
            && (self.now.saturating_duration_since(self.settled) >= LINGER || !self.connections.iter().any(|connection| self.pending(connection)))
    }

    fn pending(&self, connection: &Connection) -> bool {
        connection.written < connection.out.len()
            || connection.started && (connection.position < self.queue.end() || connection.until.is_some() || connection.replay.is_some())
            || (connection.started || connection.ended) && self.exit.is_some() && self.ended() && !connection.exited
    }

    fn held(&self) -> Option<Duration> {
        if self.reaped.is_some() {
            return None;
        }
        let end = self.queue.end();
        self.connections
            .iter()
            .filter(|connection| connection.started && end.saturating_sub(connection.position) >= WINDOW)
            .filter_map(|connection| STALL.checked_sub(self.now.saturating_duration_since(connection.progress)))
            .filter(|wait| !wait.is_zero())
            .min()
    }

    fn timeout(&self, held: Option<Duration>) -> libc::c_int {
        let now = self.now;
        let start = (self.size.is_none() && self.exit.is_none()).then(|| self.born + START_WAIT);
        let handshakes = self
            .connections
            .iter()
            .filter(|connection| !connection.started && !connection.ended)
            .map(|connection| connection.since + HANDSHAKE);
        let ending = self.ending.as_ref().filter(|ending| !ending.done);
        let check = ending.map(|ending| ending.checked + CHECK);
        let kill = ending.filter(|ending| !ending.killed).map(|ending| ending.since + KILL_WAIT);
        let drain = self.drain.filter(|_| self.exit.is_none()).map(|(since, _)| since + DRAIN);
        let linger = self.exit.filter(|_| self.retired && self.ended()).map(|_| self.settled + LINGER);
        let retry = self.retry.filter(|_| !self.retired && self.ended());
        let next = handshakes
            .chain(start)
            .chain(held.map(|wait| now + wait))
            .chain(self.restore)
            .chain(check)
            .chain(kill)
            .chain(drain)
            .chain(linger)
            .chain(retry)
            .chain(self.pause)
            .min();
        next.map_or(-1, |at| at.saturating_duration_since(now).as_millis().min(60_000) as libc::c_int + 1)
    }

    fn wake(&mut self) {
        if let Some(signals) = &self.signals {
            let mut drained = [0; 64];
            while matches!((&*signals).read(&mut drained), Ok(read) if read > 0) {}
        }
        if self.reaped.is_some() {
            return;
        }
        let kept = self.ending.is_some();
        if let Some(code) = if kept { self.ops.status() } else { self.ops.reap() } {
            self.kept = kept;
            self.exited(code);
        }
    }

    fn exited(&mut self, code: i32) {
        if self.reaped.is_none() {
            self.reaped = Some(code);
            self.input.clear();
            self.drain = Some((self.now, 0));
            for connection in &mut self.connections {
                connection.held = None;
            }
        }
    }

    fn read_output(&mut self) {
        let mut chunk = std::mem::take(&mut self.chunk);
        let max = self.drain.map_or(chunk.len(), |(_, taken)| DRAIN_BYTES.saturating_sub(taken).min(chunk.len()));
        match (&self.pty).read(&mut chunk[..max]) {
            Ok(0) if max > 0 => self.open = false,
            Ok(read) => {
                self.output(&chunk[..read]);
                if let Some((_, taken)) = &mut self.drain {
                    *taken += read;
                }
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => self.open = false,
        }
        self.chunk = chunk;
    }

    fn write_input(&mut self) {
        match (&self.pty).write(self.input.as_slices().0) {
            Ok(written) => {
                self.input.drain(..written);
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => self.input.clear(),
        }
    }

    fn output(&mut self, bytes: &[u8]) {
        let (now, end) = (self.now, self.queue.end());
        for connection in &mut self.connections {
            if connection.started && connection.position >= end {
                connection.progress = now;
            }
        }
        self.queue.push(bytes);
        let Holder { screen, history, .. } = self;
        screen.feed(bytes, &mut |main| history.push(main));
        self.screen.prune(self.history.start());
        self.prune();
    }

    fn prune(&mut self) {
        let (history, queue) = (self.history.start(), self.queue.start());
        while self.sizes.len() > SIZES || self.sizes.get(1).is_some_and(|second| second.history <= history && second.queue <= queue) {
            self.sizes.pop_front();
        }
    }

    fn sized(&mut self, cols: u16, rows: u16) {
        self.size = Some((cols, rows));
        self.screen.resize(cols, rows);
        self.records += 1;
        let size = Size {
            history: self.history.end(),
            queue: self.queue.end(),
            cols,
            rows,
            record: self.records,
        };
        let back = self.sizes.len().checked_sub(2).and_then(|index| self.sizes.get(index));
        let round = back.is_some_and(|back| back.queue != size.queue && (back.cols, back.rows) == (cols, rows));
        if self.sizes.back().is_some_and(|last| last.queue == size.queue) && !round {
            self.sizes.pop_back();
        }
        self.sizes.push_back(size);
        self.prune();
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.restore = None;
        self.ops.resize(cols, rows);
        self.sized(cols, rows);
    }

    fn repaint(&mut self) {
        if self.restore.is_none()
            && let Some((cols, rows)) = self.size
        {
            self.ops.resize(cols, if rows > 1 { rows - 1 } else { rows + 1 });
            self.restore = Some(self.now + REPAINT);
        }
    }

    fn read_connection(&mut self, index: usize) {
        let mut chunk = [0; CHUNK];
        let Some(connection) = self.connections.get_mut(index) else {
            return;
        };
        match (&connection.stream).read(&mut chunk) {
            Ok(0) if connection.ended => connection.shut = true,
            Ok(0) => connection.gone = true,
            Ok(_) if connection.ended => {}
            Ok(read) => {
                connection.decoder.push(&chunk[..read]);
                self.decode(index);
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => connection.gone = true,
        }
    }

    fn decode(&mut self, index: usize) {
        while let Some(connection) = self.connections.get_mut(index)
            && !connection.gone
            && !connection.ended
            && connection.held.is_none()
        {
            match connection.decoder.frame() {
                Ok(Some((kind, payload))) => self.frame(index, kind, payload),
                Ok(None) => return,
                Err(_) => connection.gone = true,
            }
        }
    }

    fn resume(&mut self, index: usize) {
        let room = INPUT_LIMIT.saturating_sub(self.input.len());
        let Some(connection) = self.connections.get_mut(index) else {
            return;
        };
        if connection.held.as_ref().is_some_and(|held| held.len() <= room)
            && let Some(held) = connection.held.take()
        {
            self.input.extend(held);
            self.decode(index);
        }
    }

    fn frame(&mut self, index: usize, kind: u8, payload: Vec<u8>) {
        let room = INPUT_LIMIT.saturating_sub(self.input.len());
        let Some(connection) = self.connections.get_mut(index) else {
            return;
        };
        match kind {
            wire::RUN if payload.is_empty() || payload.contains(&0) => connection.gone = true,
            wire::RUN => {
                if !connection.started && self.size.is_none() {
                    connection.run = Some(payload);
                }
            }
            wire::SIZE => self.size_frame(index, &payload),
            wire::INPUT if connection.started && self.reaped.is_some() => {}
            wire::INPUT if connection.started && payload.len() <= room => self.input.extend(payload),
            wire::INPUT if connection.started => connection.held = Some(payload),
            wire::END if left(&connection.stream) => connection.gone = true,
            wire::END => {
                connection.ended = true;
                self.end();
            }
            _ => connection.gone = true,
        }
    }

    fn size_frame(&mut self, index: usize, payload: &[u8]) {
        let valid = |&(cols, rows): &(u16, u16)| (1..=MAX_SIZE).contains(&cols) && (1..=MAX_SIZE).contains(&rows);
        let Some((cols, rows)) = wire::sized(payload).filter(valid) else {
            return;
        };
        let started = self.connections.iter().filter(|connection| connection.started).count();
        let Some(connection) = self.connections.get_mut(index) else {
            return;
        };
        if connection.started {
            if self.size == Some((cols, rows)) {
                self.ops.winch();
            } else {
                self.resize(cols, rows);
            }
            return;
        }
        if started >= CLIENTS {
            connection.gone = true;
            return;
        }
        connection.started = true;
        let told = match self.size {
            None if self.exit.is_none() && self.ending.is_none() => {
                self.start(index, cols, rows);
                true
            }
            None => false,
            Some(size) if size == (cols, rows) => false,
            Some(_) => {
                self.resize(cols, rows);
                true
            }
        };
        self.replay(index, told);
    }

    fn start(&mut self, index: usize, cols: u16, rows: u16) {
        let run = self.connections.get_mut(index).and_then(|connection| connection.run.take());
        for connection in &mut self.connections {
            connection.run = None;
        }
        self.sized(cols, rows);
        if self.ops.spawn(run.as_deref(), cols, rows).is_err() {
            self.exited(127);
        }
    }

    fn end(&mut self) {
        if self.size.is_none() {
            if self.exit.is_none() {
                self.finish(0);
            }
            return;
        }
        if self.ending.is_none() {
            self.ops.signal(libc::SIGHUP);
            self.ending = Some(Ending {
                since: self.now,
                checked: self.now,
                killed: false,
                done: false,
            });
        }
    }

    fn replay(&mut self, index: usize, told: bool) {
        let end = self.history.end();
        let tracker = self.screen.tracker();
        let (at, modes) = tracker.replay(self.history.start()).unwrap_or((end, tracker.modes()));
        let size = modes.size();
        let mut payload = wire::size(size.0, size.1).to_vec();
        payload.extend_from_slice(&modes.preamble());
        let (split, tail, repaint) = match self.screen.entry() {
            Some((entry, modes)) if *entry >= self.queue.start() => (*entry, tracker.modes().transition(modes), false),
            entry => (self.queue.end(), tracker.modes().transition(self.screen.modes()), entry.is_some() && !told),
        };
        let sized = self
            .sizes
            .iter()
            .take_while(|record| record.history <= at && record.queue <= split)
            .last()
            .map_or(0, |record| record.record);
        let (now, until) = (self.now, self.queue.end());
        let Some(connection) = self.connections.get_mut(index) else {
            return;
        };
        wire::encode(wire::REPLAY, &payload, &mut connection.out);
        connection.replay = Some(Replay { at, until: end, split, tail });
        connection.position = split;
        connection.until = Some(until);
        connection.sized = sized;
        connection.size = size;
        connection.progress = now;
        if repaint {
            self.repaint();
        }
    }

    fn write_connection(&mut self, index: usize) {
        for _ in 0..WRITES {
            let Some(connection) = self.connections.get_mut(index) else {
                return;
            };
            if connection.written == connection.out.len() {
                connection.out.clear();
                connection.written = 0;
                if !self.next(index) {
                    return;
                }
                continue;
            }
            match (&connection.stream).write(&connection.out[connection.written..]) {
                Ok(written) => {
                    connection.written += written;
                    if written > 0 {
                        connection.progress = self.now;
                    }
                }
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return,
                Err(_) => return connection.gone = true,
            }
        }
    }

    fn next(&mut self, index: usize) -> bool {
        let exit = self.exit.filter(|_| self.ended());
        let Holder {
            connections,
            sizes,
            history,
            queue,
            ..
        } = self;
        let Some(connection) = connections.get_mut(index) else {
            return false;
        };
        if !connection.started {
            return match exit {
                Some(code) if connection.ended && !connection.exited => {
                    connection.exited = true;
                    wire::encode(wire::EXIT, &code.to_be_bytes(), &mut connection.out);
                    true
                }
                _ => false,
            };
        }
        if connection.position < queue.start() || connection.replay.as_ref().is_some_and(|replay| replay.at < history.start()) {
            self.replay(index, false);
            return true;
        }
        let out = &mut connection.out;
        if let Some(replay) = &mut connection.replay {
            let change = change(sizes, connection.sized, replay.split);
            match change {
                Some(size) if size.history <= replay.at => {
                    wire::encode(wire::RESIZE, &wire::size(size.cols, size.rows), out);
                    connection.sized = size.record;
                    connection.size = (size.cols, size.rows);
                }
                _ if replay.at < replay.until => {
                    let limit = change.map_or(replay.until, |size| size.history.min(replay.until));
                    let data = history.slice(replay.at, span(replay.at, limit));
                    wire::encode(wire::DATA, data, out);
                    replay.at = replay.at.saturating_add(data.len() as u64);
                }
                _ => {
                    let force = sizes.iter().take_while(|size| size.queue <= replay.split).last();
                    match force.filter(|size| (size.cols, size.rows) != connection.size) {
                        Some(size) => {
                            wire::encode(wire::RESIZE, &wire::size(size.cols, size.rows), out);
                            connection.size = (size.cols, size.rows);
                        }
                        None => {
                            if !replay.tail.is_empty() {
                                wire::encode(wire::DATA, &replay.tail, out);
                            }
                            connection.replay = None;
                        }
                    }
                }
            }
            return true;
        }
        if let Some(until) = connection.until {
            let change = change(sizes, connection.sized, until);
            match change {
                Some(size) if size.queue <= connection.position => {
                    wire::encode(wire::RESIZE, &wire::size(size.cols, size.rows), out);
                    connection.sized = size.record;
                    connection.size = (size.cols, size.rows);
                }
                _ if connection.position >= until => {
                    wire::encode(wire::REPLAYED, &[], out);
                    connection.until = None;
                }
                _ => {
                    let limit = change.map_or(until, |size| size.queue);
                    let data = queue.slice(connection.position, span(connection.position, limit));
                    wire::encode(wire::DATA, data, out);
                    connection.position = connection.position.saturating_add(data.len() as u64);
                }
            }
            return true;
        }
        if connection.position < queue.end() {
            let data = queue.slice(connection.position, LIMIT);
            wire::encode(wire::DATA, data, out);
            connection.position = connection.position.saturating_add(data.len() as u64);
            return true;
        }
        match exit {
            Some(code) if !connection.exited => {
                connection.exited = true;
                wire::encode(wire::EXIT, &code.to_be_bytes(), out);
                true
            }
            _ => false,
        }
    }
}

fn left(stream: &UnixStream) -> bool {
    let mut fd = watch(Some(stream.as_raw_fd()), libc::POLLOUT);
    let polled = unsafe { libc::poll(&mut fd, 1, 0) };
    polled > 0 && fd.revents & (libc::POLLHUP | libc::POLLERR) != 0
}

fn change(sizes: &VecDeque<Size>, after: u64, until: u64) -> Option<Size> {
    sizes.iter().find(|size| size.record > after && size.queue <= until).copied()
}

fn span(from: u64, to: u64) -> usize {
    usize::try_from(to.saturating_sub(from)).unwrap_or(LIMIT).min(LIMIT)
}

fn watch(fd: Option<libc::c_int>, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd: fd.filter(|_| events != 0).unwrap_or(-1),
        events,
        revents: 0,
    }
}

fn flag(on: bool, event: libc::c_short) -> libc::c_short {
    if on { event } else { 0 }
}

fn ready(fd: &libc::pollfd, event: libc::c_short) -> bool {
    fd.fd >= 0 && fd.events & event != 0 && fd.revents & (event | libc::POLLHUP | libc::POLLERR) != 0
}

#[cfg(any(target_os = "linux", test))]
fn member(stat: &[u8], pid: i32, shell: i32) -> Option<bool> {
    let close = stat.iter().rposition(|&byte| byte == b')')?;
    let mut fields = stat.get(close + 1..)?.split(u8::is_ascii_whitespace).filter(|field| !field.is_empty());
    let state = *fields.next()?.first()?;
    let session: i32 = std::str::from_utf8(fields.nth(2)?).ok()?.parse().ok()?;
    Some(!matches!(state, b'Z' | b'X') && (session == shell || pid == shell))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) use system::start;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn start(_: &str, _: super::Pinned) -> io::Result<()> {
    Err(super::unsupported())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod system {
    use std::ffi::{CString, OsString};
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, ErrorKind, Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::Instant;

    use super::super::{Dial, HOST_WAIT, Pinned};
    use super::{HISTORY, Holder, Ops, QUEUE};

    #[cfg(target_os = "linux")]
    use libc::__errno_location as errno;
    #[cfg(target_os = "macos")]
    use libc::__error as errno;

    static SIGNALS: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_child(_: libc::c_int) {
        let fd = SIGNALS.load(Ordering::Relaxed);
        if fd >= 0 {
            unsafe {
                let saved = *errno();
                libc::write(fd, [0u8].as_ptr().cast(), 1);
                *errno() = saved;
            }
        }
    }

    struct System {
        master: RawFd,
        slave: Option<OwnedFd>,
        shell: CString,
        login: CString,
        env: Vec<CString>,
        home: Option<CString>,
        pid: libc::pid_t,
        lock: File,
        socket: String,
        pinned: Pinned,
        umask: libc::mode_t,
    }

    impl System {
        fn new(master: RawFd, slave: OwnedFd, lock: File, socket: String, pinned: Pinned, umask: libc::mode_t) -> System {
            let shell = std::env::var_os("SHELL")
                .filter(|shell| !shell.is_empty())
                .unwrap_or_else(|| OsString::from("/bin/sh"));
            let shell = CString::new(shell.into_vec()).unwrap_or_else(|_| c"/bin/sh".to_owned());
            let base = shell.as_bytes().rsplit(|&byte| byte == b'/').next().unwrap_or_default();
            let login = CString::new([b"-", base].concat()).unwrap_or_else(|_| c"-sh".to_owned());
            let env = std::env::vars_os()
                .filter(|(key, _)| key != "TERM")
                .filter_map(|(key, value)| CString::new([key.as_bytes(), b"=", value.as_bytes()].concat()).ok())
                .chain([c"TERM=xterm-256color".to_owned()])
                .collect();
            let home = std::env::var_os("HOME").and_then(|home| CString::new(home.into_vec()).ok());
            System {
                master,
                slave: Some(slave),
                shell,
                login,
                env,
                home,
                pid: 0,
                lock,
                socket,
                pinned,
                umask,
            }
        }
    }

    impl Ops for System {
        fn spawn(&mut self, run: Option<&[u8]>, cols: u16, rows: u16) -> io::Result<()> {
            let slave = self.slave.take().ok_or_else(|| io::Error::other("the shell has started"))?;
            self.resize(cols, rows);
            let command = run.map(CString::new).transpose().map_err(io::Error::other)?;
            let mut argv = match &command {
                Some(command) => vec![self.shell.as_ptr(), c"-c".as_ptr(), command.as_ptr()],
                None => vec![self.login.as_ptr()],
            };
            argv.push(std::ptr::null());
            let mut envp: Vec<*const libc::c_char> = self.env.iter().map(|entry| entry.as_ptr()).collect();
            envp.push(std::ptr::null());
            let home = self.home.as_ref().map(|home| home.as_ptr());
            let (mut all, mut before): (libc::sigset_t, libc::sigset_t) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
            unsafe {
                libc::sigfillset(&mut all);
                libc::sigprocmask(libc::SIG_SETMASK, &all, &mut before);
            }
            let pid = unsafe { libc::fork() };
            if pid == 0 {
                unsafe {
                    let slave = slave.as_raw_fd();
                    if libc::setsid() < 0 || libc::ioctl(slave, libc::TIOCSCTTY as _, 0) < 0 {
                        libc::_exit(127);
                    }
                    for target in 0..3 {
                        if libc::dup2(slave, target) < 0 {
                            libc::_exit(127);
                        }
                    }
                    if slave > 2 {
                        libc::close(slave);
                    }
                    for signal in [libc::SIGHUP, libc::SIGPIPE, libc::SIGCHLD] {
                        libc::signal(signal, libc::SIG_DFL);
                    }
                    let mut empty: libc::sigset_t = std::mem::zeroed();
                    libc::sigemptyset(&mut empty);
                    libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut());
                    libc::umask(self.umask);
                    if let Some(home) = home {
                        libc::chdir(home);
                    }
                    libc::execve(self.shell.as_ptr(), argv.as_ptr(), envp.as_ptr());
                    libc::_exit(127);
                }
            }
            let error = io::Error::last_os_error();
            unsafe { libc::sigprocmask(libc::SIG_SETMASK, &before, std::ptr::null_mut()) };
            if pid < 0 {
                return Err(error);
            }
            self.pid = pid;
            Ok(())
        }

        fn resize(&mut self, cols: u16, rows: u16) {
            let size = libc::winsize {
                ws_row: rows,
                ws_col: cols,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            unsafe { libc::ioctl(self.master, libc::TIOCSWINSZ as _, &size) };
        }

        #[cfg(target_os = "macos")]
        fn winch(&mut self) {
            if let Some(info) = foreground(self.master) {
                unsafe { libc::kill(-(info.pbsi_pgid as i32), libc::SIGWINCH) };
            }
        }

        #[cfg(target_os = "linux")]
        fn winch(&mut self) {
            let mut group: libc::pid_t = 0;
            if unsafe { libc::ioctl(self.master, libc::TIOCGPGRP as _, &mut group) } == 0 && group > 0 {
                unsafe { libc::kill(-group, libc::SIGWINCH) };
            }
        }

        fn signal(&mut self, signal: libc::c_int) -> Option<usize> {
            if self.pid <= 0 {
                return Some(0);
            }
            let mut count = 0;
            let mut send = |pid| {
                if unsafe { libc::kill(pid, signal) } == 0 {
                    count += 1;
                    return Some(());
                }
                passed_over(&io::Error::last_os_error()).then_some(())
            };
            #[cfg(target_os = "macos")]
            for pid in pids()? {
                if pid <= 0 {
                    continue;
                }
                if pid != self.pid {
                    let session = unsafe { libc::getsid(pid) };
                    if session < 0 && !vanished(&io::Error::last_os_error()) {
                        return None;
                    }
                    if session != self.pid {
                        continue;
                    }
                }
                match process(pid) {
                    Ok(info) if info.pbsi_status != libc::SZOMB => send(pid)?,
                    Ok(_) => {}
                    Err(error) if vanished(&error) => {}
                    Err(_) => return None,
                }
            }
            #[cfg(target_os = "linux")]
            for entry in fs::read_dir("/proc").ok()? {
                let entry = entry.ok()?;
                let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<libc::pid_t>().ok()) else {
                    continue;
                };
                let stat = match fs::read(format!("/proc/{pid}/stat")) {
                    Ok(stat) => stat,
                    Err(error) if passed_over(&error) => continue,
                    Err(_) => return None,
                };
                if super::member(&stat, pid, self.pid)? {
                    send(pid)?;
                }
            }
            Some(count)
        }

        fn status(&mut self) -> Option<i32> {
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            let found =
                self.pid > 0 && unsafe { libc::waitid(libc::P_PID, self.pid as libc::id_t, &mut info, flags) } == 0 && unsafe { info.si_pid() } == self.pid;
            found.then(|| {
                let status = unsafe { info.si_status() };
                if info.si_code == libc::CLD_EXITED { status } else { 128 + status }
            })
        }

        fn reap(&mut self) -> Option<i32> {
            let mut status = 0;
            let reaped = self.pid > 0 && unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) } == self.pid;
            reaped.then(|| {
                if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status)
                } else {
                    128 + libc::WTERMSIG(status)
                }
            })
        }

        fn peer(&self, stream: &UnixStream) -> Option<u32> {
            super::super::peer(stream)
        }

        fn retire(&mut self) -> bool {
            if unsafe { libc::flock(self.lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return false;
            }
            if self.lock.metadata().is_ok_and(|lock| std::os::unix::fs::MetadataExt::nlink(&lock) > 0) && super::super::current(&self.pinned).unwrap_or(false) {
                let _ = fs::remove_file(&self.socket);
            }
            unsafe { libc::flock(self.lock.as_raw_fd(), libc::LOCK_UN) };
            true
        }
    }

    #[cfg(target_os = "macos")]
    fn process(pid: i32) -> io::Result<libc::proc_bsdshortinfo> {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdshortinfo>::zeroed();
        let size = size_of_val(&info) as i32;
        let read = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
        if read <= 0 {
            return Err(io::Error::last_os_error());
        }
        if read != size {
            return Err(io::Error::other("incomplete process info"));
        }
        Ok(unsafe { info.assume_init() })
    }

    #[cfg(target_os = "macos")]
    pub(super) fn foreground(master: RawFd) -> Option<libc::proc_bsdshortinfo> {
        let group = unsafe { libc::tcgetpgrp(master) };
        let mut pid = 0i32;
        if group <= 1 || unsafe { libc::proc_listpgrppids(group, (&raw mut pid).cast(), size_of_val(&pid) as i32) } != 1 || pid <= 0 {
            return None;
        }
        let info = process(pid).ok()?;
        (info.pbsi_pgid == group as u32).then_some(info)
    }

    #[cfg(target_os = "macos")]
    fn pids() -> Option<Vec<i32>> {
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return None;
        }
        let bytes = count.checked_mul(size_of::<i32>() as i32)?;
        let mut pids = vec![0i32; count as usize];
        let found = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if found <= 0 || found >= count {
            return None;
        }
        pids.truncate(found as usize);
        Some(pids)
    }

    fn vanished(error: &io::Error) -> bool {
        error.kind() == ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
    }

    fn passed_over(error: &io::Error) -> bool {
        vanished(error) || error.raw_os_error() == Some(libc::EPERM)
    }

    fn check(result: libc::c_int) -> io::Result<libc::c_int> {
        if result < 0 { Err(io::Error::last_os_error()) } else { Ok(result) }
    }

    fn openpty() -> io::Result<(File, OwnedFd)> {
        let (mut master, mut slave) = (0, 0);
        let null = std::ptr::null_mut();
        check(unsafe { libc::openpty(&mut master, &mut slave, null, std::ptr::null_mut(), std::ptr::null_mut()) })?;
        let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        for fd in [&master, &slave] {
            check(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) })?;
        }
        let flags = check(unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) })?;
        check(unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) })?;
        Ok((File::from(master), slave))
    }

    fn pipe(flags: libc::c_int) -> io::Result<(File, File)> {
        let mut fds = [0; 2];
        #[cfg(target_os = "linux")]
        check(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | flags) })?;
        #[cfg(target_os = "macos")]
        check(unsafe { libc::pipe(fds.as_mut_ptr()) })?;
        let ends = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
        #[cfg(target_os = "macos")]
        for fd in fds {
            check(unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) })?;
            if flags != 0 {
                let current = check(unsafe { libc::fcntl(fd, libc::F_GETFL) })?;
                check(unsafe { libc::fcntl(fd, libc::F_SETFL, current | flags) })?;
            }
        }
        Ok(ends)
    }

    #[cfg(all(test, target_os = "macos"))]
    pub(super) fn test_holder(root: &Path) -> Holder<impl Ops> {
        let uid = super::super::uid();
        let pinned = super::super::pin(root, uid, true).unwrap().unwrap();
        let lock = File::create(root.join("sessions/lock")).unwrap();
        let socket = root.join("test.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (master, slave) = openpty().unwrap();
        let mut system = System::new(master.as_raw_fd(), slave, lock, socket.to_str().unwrap().into(), pinned, 0o027);
        system.shell = c"/bin/sh".into();
        system.login = c"sh".into();
        system.env = vec![c"PATH=/usr/bin:/bin".into(), c"PS1=".into()];
        system.home = Some(CString::new(root.as_os_str().as_bytes()).unwrap());
        for flags in [0, libc::O_NONBLOCK] {
            let (read, write) = pipe(flags).unwrap();
            for fd in [read, write] {
                assert_eq!(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
                assert_eq!(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) } & libc::O_NONBLOCK, flags);
            }
        }
        Holder::new(system, master, Some(listener), None, uid, (QUEUE, HISTORY), Instant::now())
    }

    pub(in super::super) fn start(name: &str, pinned: Pinned) -> io::Result<()> {
        let (mut ready, done) = pipe(0)?;
        let child = check(unsafe { libc::fork() })?;
        if child == 0 {
            drop(ready);
            unsafe { libc::setsid() };
            match unsafe { libc::fork() } {
                0 => {}
                -1 => unsafe { libc::_exit(1) },
                _ => unsafe { libc::_exit(0) },
            }
            let code = i32::from(hold(name, pinned, done).is_err());
            unsafe { libc::_exit(code) };
        }
        drop(done);
        let mut status = 0;
        while unsafe { libc::waitpid(child, &mut status, 0) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != ErrorKind::Interrupted {
                return Err(error);
            }
        }
        let mut byte = [0];
        loop {
            match ready.read(&mut byte) {
                Ok(1) => return Ok(()),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                _ => return Err(io::Error::other("the session did not start")),
            }
        }
    }

    fn hold(name: &str, pinned: Pinned, mut done: File) -> io::Result<()> {
        unsafe {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        }
        let null = OpenOptions::new().read(true).write(true).open("/dev/null")?;
        for target in 0..3 {
            check(unsafe { libc::dup2(null.as_raw_fd(), target) })?;
        }
        drop(null);
        let umask = crate::umask();
        let (signals, wake) = pipe(libc::O_NONBLOCK)?;
        SIGNALS.store(wake.as_raw_fd(), Ordering::Relaxed);
        unsafe {
            libc::signal(libc::SIGCHLD, on_child as *const () as libc::sighandler_t);
            let mut child: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut child);
            libc::sigaddset(&mut child, libc::SIGCHLD);
            libc::sigprocmask(libc::SIG_UNBLOCK, &child, std::ptr::null_mut());
        }
        let (master, slave) = openpty()?;
        let socket = format!("{name}.sock");
        let lock = super::super::admit(Path::new(""), &pinned, Instant::now() + HOST_WAIT)?.ok_or_else(|| io::Error::other("the sessions were ended"))?;
        match super::super::dial(Path::new(&socket), Instant::now())? {
            Dial::Stale => super::super::remove(Path::new(&socket))?,
            Dial::Open(_) | Dial::Busy => return Err(io::Error::other("the session is already running")),
        }
        let listener = UnixListener::bind(&socket)?;
        if let Err(error) = listener.set_nonblocking(true) {
            let _ = fs::remove_file(&socket);
            return Err(error);
        }
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_UN) };
        let system = System::new(master.as_raw_fd(), slave, lock, socket, pinned, umask);
        let uid = unsafe { libc::getuid() };
        let mut holder = Holder::new(system, master, Some(listener), Some(signals), uid, (QUEUE, HISTORY), Instant::now());
        let _ = done.write_all(&[1]);
        drop(done);
        let result = loop {
            match holder.turn(Instant::now, true) {
                Ok(false) => {}
                Ok(true) => break Ok(()),
                Err(error) => break Err(error),
            }
        };
        if result.is_err() {
            while !holder.ops.retire() {
                std::thread::sleep(super::CHECK);
            }
        }
        drop(holder);
        drop(wake);
        result
    }
}
#[cfg(test)]
mod tests {
    use std::net::Shutdown;
    use std::os::fd::OwnedFd;

    use super::*;

    const UID: u32 = 4242;
    const RINGS: (usize, usize) = (QUEUE, HISTORY);

    #[derive(Default)]
    struct Fake {
        spawned: Vec<(Option<Vec<u8>>, u16, u16)>,
        resized: Vec<(u16, u16)>,
        winched: usize,
        signals: Vec<libc::c_int>,
        alive: usize,
        survivors: usize,
        blind: bool,
        code: Option<i32>,
        reaps: usize,
        peer: u32,
        busy: bool,
        retired: usize,
    }

    impl Ops for Fake {
        fn spawn(&mut self, run: Option<&[u8]>, cols: u16, rows: u16) -> io::Result<()> {
            self.spawned.push((run.map(<[u8]>::to_vec), cols, rows));
            Ok(())
        }

        fn resize(&mut self, cols: u16, rows: u16) {
            self.resized.push((cols, rows));
        }

        fn winch(&mut self) {
            self.winched += 1;
        }

        fn signal(&mut self, signal: libc::c_int) -> Option<usize> {
            if signal != 0 {
                self.signals.push(signal);
            }
            if signal == libc::SIGKILL {
                self.alive = self.survivors;
            }
            (!self.blind).then_some(self.alive)
        }

        fn status(&mut self) -> Option<i32> {
            self.code
        }

        fn reap(&mut self) -> Option<i32> {
            self.reaps += 1;
            self.code.take()
        }

        fn peer(&self, _: &UnixStream) -> Option<u32> {
            Some(self.peer)
        }

        fn retire(&mut self) -> bool {
            self.retired += 1;
            !self.busy
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Piece {
        Hello(Hello),
        Replay(u16, u16, Vec<u8>),
        Data(Vec<u8>),
        Resize(u16, u16),
        Replayed,
        Exit(i32),
    }

    struct Client {
        stream: UnixStream,
        decoder: Decoder,
        pieces: Vec<Piece>,
        closed: bool,
    }

    impl Client {
        fn new(stream: UnixStream) -> Client {
            stream.set_nonblocking(true).unwrap();
            Client {
                stream,
                decoder: Decoder::default(),
                pieces: Vec::new(),
                closed: false,
            }
        }

        fn read(&mut self) -> usize {
            let (mut chunk, mut total) = (vec![0; 64 << 10], 0);
            loop {
                match (&self.stream).read(&mut chunk) {
                    Ok(0) => {
                        self.closed = true;
                        break;
                    }
                    Ok(read) => {
                        total += read;
                        self.decoder.push(&chunk[..read]);
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => {
                        self.closed = true;
                        break;
                    }
                }
            }
            while let Some((kind, payload)) = self.decoder.frame().unwrap() {
                let piece = match kind {
                    wire::HELLO => Piece::Hello(Hello::parse(&payload).unwrap()),
                    wire::REPLAY => {
                        let (cols, rows) = wire::sized(&payload).unwrap();
                        Piece::Replay(cols, rows, payload[4..].to_vec())
                    }
                    wire::DATA => {
                        if let Some(Piece::Data(data)) = self.pieces.last_mut() {
                            data.extend_from_slice(&payload);
                            continue;
                        }
                        Piece::Data(payload)
                    }
                    wire::RESIZE => {
                        let (cols, rows) = wire::sized(&payload).unwrap();
                        Piece::Resize(cols, rows)
                    }
                    wire::REPLAYED => Piece::Replayed,
                    wire::EXIT => Piece::Exit(wire::exit(&payload).unwrap()),
                    other => panic!("frame of kind {other}"),
                };
                self.pieces.push(piece);
            }
            total
        }

        fn send(&self, kind: u8, payload: &[u8]) {
            let mut frame = Vec::new();
            wire::encode(kind, payload, &mut frame);
            (&self.stream).write_all(&frame).unwrap();
        }

        fn take(&mut self) -> Vec<Piece> {
            std::mem::take(&mut self.pieces)
        }

        fn data(&self) -> Vec<u8> {
            self.pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Data(data) => Some(data.as_slice()),
                    _ => None,
                })
                .flatten()
                .copied()
                .collect()
        }

        fn count(&self, kind: fn(&Piece) -> bool) -> usize {
            self.pieces.iter().filter(|piece| kind(piece)).count()
        }
    }

    #[cfg(target_os = "macos")]
    mod mac {
        use super::super::super::tests::directory;
        use super::super::system;
        use super::*;

        fn connect(root: &std::path::Path) -> Client {
            let client = Client::new(UnixStream::connect(root.join("test.sock")).unwrap());
            client.send(wire::SIZE, &wire::size(80, 24));
            client
        }

        fn until<O: Ops>(holder: &mut Holder<O>, mut ready: impl FnMut(&Holder<O>) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(8);
            while !ready(holder) {
                assert!(Instant::now() < deadline, "session did not reach expected state");
                holder.turn(Instant::now, false).unwrap();
                holder.wake();
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn end(holder: &mut Holder<impl Ops>, client: &Client) {
            client.send(wire::END, &[]);
            until(holder, |h| h.retired && h.ended() && h.reaped.is_some());
        }

        #[test]
        fn mac_session_keeps_shell_after_detach() {
            let dir = directory();
            let mut holder = system::test_holder(dir.path());
            let mut first = connect(dir.path());
            first.send(wire::INPUT, b"echo hi\n");
            until(&mut holder, |_| {
                first.read();
                first.data().windows(5).any(|w| w == b"\nhi\r\n")
            });
            let shell = unsafe { libc::tcgetpgrp(holder.pty.as_raw_fd()) };
            assert!(shell > 0);
            drop(first);
            until(&mut holder, |h| h.connections.is_empty());
            let mut second = connect(dir.path());
            until(&mut holder, |_| {
                second.read();
                second.pieces.contains(&Piece::Replayed)
            });
            assert!(
                second
                    .pieces
                    .iter()
                    .take_while(|p| **p != Piece::Replayed)
                    .any(|p| matches!(p, Piece::Data(bytes) if bytes.windows(5).any(|w| w == b"\nhi\r\n")))
            );
            assert_eq!(unsafe { libc::tcgetpgrp(holder.pty.as_raw_fd()) }, shell);
            assert_eq!(holder.ops.signal(0), Some(1));
            assert!(holder.reaped.is_none());
            end(&mut holder, &second);
        }

        #[test]
        fn mac_shell_gets_the_umask_the_holder_was_started_with() {
            let dir = directory();
            let mut holder = system::test_holder(dir.path());
            let mut client = connect(dir.path());
            client.send(wire::INPUT, b"umask\n");
            until(&mut holder, |_| {
                client.read();
                client.data().windows(7).any(|w| w == b"\n0027\r\n")
            });
            end(&mut holder, &client);
        }

        #[test]
        fn mac_foreground_is_found() {
            let dir = directory();
            let mut holder = system::test_holder(dir.path());
            let client = connect(dir.path());
            client.send(wire::INPUT, b"sleep 30\n");
            until(&mut holder, |h| {
                system::foreground(h.pty.as_raw_fd()).is_some_and(|info| info.pbsi_comm.map(|c| c as u8).starts_with(b"sleep\0"))
            });
            assert_eq!(holder.ops.signal(0), Some(2));
            end(&mut holder, &client);
        }
    }

    struct Rig {
        holder: Holder<Fake>,
        program: UnixStream,
        wake: UnixStream,
        t: Instant,
    }

    fn rig(rings: (usize, usize)) -> Rig {
        let (pty, program) = UnixStream::pair().unwrap();
        let (signals, wake) = UnixStream::pair().unwrap();
        for stream in [&pty, &program, &signals] {
            stream.set_nonblocking(true).unwrap();
        }
        let t = Instant::now();
        let fake = Fake { peer: UID, ..Fake::default() };
        let pty = File::from(OwnedFd::from(pty));
        let signals = File::from(OwnedFd::from(signals));
        Rig {
            holder: Holder::new(fake, pty, None, Some(signals), UID, rings, t),
            program,
            wake,
            t,
        }
    }

    impl Rig {
        fn at(&self, ms: u64) -> Instant {
            self.t + Duration::from_millis(ms)
        }

        fn connect(&mut self) -> Client {
            let (ours, theirs) = UnixStream::pair().unwrap();
            self.holder.accept(ours);
            Client::new(theirs)
        }

        fn turn(&mut self, now: Instant) -> bool {
            self.holder.turn(|| now, false).unwrap()
        }

        fn run(&mut self, now: Instant, clients: &mut [&mut Client]) -> bool {
            let mut quiet = 0;
            for _ in 0..100_000 {
                let done = self.turn(now);
                let read: usize = clients.iter_mut().map(|client| client.read()).sum();
                if done {
                    return true;
                }
                quiet = if read == 0 { quiet + 1 } else { 0 };
                if quiet >= 4 {
                    if clients.iter().filter(|client| !client.closed).count() <= self.holder.connections.len() {
                        return false;
                    }
                    std::thread::yield_now();
                }
            }
            panic!("the holder never settled");
        }

        fn started(&mut self, now: Instant, cols: u16, rows: u16) -> Client {
            let mut client = self.connect();
            client.send(wire::SIZE, &wire::size(cols, rows));
            self.run(now, &mut [&mut client]);
            assert_eq!(client.pieces.last(), Some(&Piece::Replayed));
            client.take();
            client
        }

        fn shell(&mut self, cols: u16, rows: u16) {
            let client = self.started(self.t, cols, rows);
            drop(client);
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                self.turn(self.t);
                if self.holder.connections.is_empty() {
                    break;
                }
                assert!(Instant::now() < deadline, "the shell client did not detach");
                std::thread::yield_now();
            }
        }

        fn pump(&mut self, data: &[u8], written: &mut usize) {
            while *written < data.len() {
                match (&self.program).write(&data[*written..]) {
                    Ok(wrote) => *written += wrote,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => return,
                    Err(error) => panic!("{error}"),
                }
            }
        }

        fn signal_exit(&mut self, code: i32) {
            self.holder.ops.code = Some(code);
            (&self.wake).write_all(b"x").unwrap();
        }
    }

    fn lines(count: usize) -> Vec<u8> {
        (0..count).flat_map(|line| format!("line {line:08}\r\n").into_bytes()).collect()
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|window| window == needle)
    }

    fn preamble(holder: &Holder<Fake>) -> Vec<u8> {
        holder.screen.tracker().replay(holder.history.start()).unwrap().1.preamble()
    }

    #[test]
    fn a_connection_gets_hello_first_and_nothing_else_before_its_size() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        rig.holder.output(b"some output\r\n");
        let mut b = rig.connect();
        rig.run(rig.t, &mut [&mut a, &mut b]);
        let [Piece::Hello(hello)] = b.take()[..] else { panic!("not only a hello") };
        assert_eq!((hello.protocol, hello.attached), (wire::PROTOCOL, 1));
        assert!(hello.created.abs_diff(crate::now()) <= 2);
        assert_eq!(a.take(), [Piece::Data(b"some output\r\n".to_vec())]);
        b.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut [&mut b]);
        let expected = [
            Piece::Replay(80, 24, preamble(&rig.holder)),
            Piece::Data(b"some output\r\n".to_vec()),
            Piece::Replayed,
        ];
        assert_eq!(b.take(), expected);
    }

    #[test]
    fn a_hello_cut_by_a_full_socket_is_finished_before_anything_else() {
        let mut rig = rig(RINGS);
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let mut junk = 0;
        while let Ok(wrote) = (&ours).write(&[b'x'; 1000]) {
            junk += wrote;
        }
        rig.holder.accept(ours);
        let client = Client::new(theirs);
        client.send(wire::SIZE, &wire::size(80, 24));
        let mut raw = Vec::new();
        let mut chunk = vec![0; 4096];
        for _ in 0..10_000 {
            rig.turn(rig.t);
            if let Ok(read) = (&client.stream).read(&mut chunk[..4096.min(junk + 64 - raw.len().min(junk))]) {
                raw.extend_from_slice(&chunk[..read]);
            }
            if raw.len() > junk && rig.holder.connections[0].replay.is_none() && !rig.holder.pending(&rig.holder.connections[0]) {
                break;
            }
        }
        while let Ok(read) = (&client.stream).read(&mut chunk) {
            raw.extend_from_slice(&chunk[..read]);
        }
        assert!(raw[..junk].iter().all(|&byte| byte == b'x'));
        let mut decoder = Decoder::default();
        decoder.push(&raw[junk..]);
        let kinds: Vec<u8> = std::iter::from_fn(|| decoder.frame().unwrap().map(|(kind, _)| kind)).collect();
        assert_eq!(kinds, [wire::HELLO, wire::REPLAY, wire::REPLAYED]);

        let mut client = rig.connect();
        let connection = rig.holder.connections.last_mut().unwrap();
        assert_eq!(connection.out.first(), Some(&wire::HELLO));
        (&connection.stream).write_all(&connection.out[..3]).unwrap();
        connection.written = 3;
        client.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut [&mut client]);
        assert!(matches!(client.take()[..], [Piece::Hello(_), Piece::Replay(80, 24, _), Piece::Replayed]));
    }

    #[test]
    fn a_peer_of_another_user_is_closed() {
        let mut rig = rig(RINGS);
        rig.holder.ops.peer = UID + 1;
        let mut client = rig.connect();
        rig.run(rig.t, &mut [&mut client]);
        assert!(client.closed && client.pieces.is_empty());
        assert!(rig.holder.connections.is_empty());
    }

    #[test]
    fn the_first_valid_size_starts_the_shell_at_that_size() {
        let mut rig = rig(RINGS);
        let mut client = rig.connect();
        client.send(wire::SIZE, &wire::size(0, 0));
        rig.run(rig.t, &mut [&mut client]);
        assert!(rig.holder.ops.spawned.is_empty() && rig.holder.size.is_none());
        client.send(wire::SIZE, &wire::size(100, 30));
        rig.run(rig.t, &mut [&mut client]);
        assert_eq!(rig.holder.ops.spawned, [(None, 100, 30)]);
        assert_eq!(rig.holder.size, Some((100, 30)));
        assert!(matches!(client.take()[..], [Piece::Hello(_), Piece::Replay(100, 30, _), Piece::Replayed]));
    }

    #[test]
    fn the_runs_of_other_connections_are_dropped_when_the_shell_starts() {
        let mut rig = rig(RINGS);
        let mut other = rig.connect();
        other.send(wire::RUN, b"never");
        let mut starter = rig.connect();
        starter.send(wire::RUN, b"first");
        starter.send(wire::RUN, b"last");
        rig.run(rig.t, &mut [&mut other, &mut starter]);
        starter.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut [&mut other, &mut starter]);
        assert_eq!(rig.holder.ops.spawned, [(Some(b"last".to_vec()), 80, 24)]);
        assert!(rig.holder.connections.iter().all(|connection| connection.run.is_none()));
    }

    #[test]
    fn the_run_of_the_connection_that_starts_the_shell_is_its_command() {
        let mut rig = self::rig(RINGS);
        let (mut a, mut b) = (rig.connect(), rig.connect());
        a.send(wire::RUN, b"from a");
        rig.run(rig.t, &mut [&mut a, &mut b]);
        b.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut [&mut a, &mut b]);
        assert_eq!(rig.holder.ops.spawned, [(None, 80, 24)]);
        a.send(wire::SIZE, &wire::size(80, 24));
        let mut c = rig.connect();
        c.send(wire::RUN, b"later");
        c.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut [&mut a, &mut b, &mut c]);
        assert_eq!(rig.holder.ops.spawned.len(), 1);
        assert!(!a.closed && !c.closed);

        let mut rig = self::rig(RINGS);
        let (mut empty, mut nul, mut kept) = (rig.connect(), rig.connect(), rig.connect());
        empty.send(wire::RUN, b"");
        nul.send(wire::RUN, b"echo a\0b");
        kept.send(wire::RUN, b"echo kept");
        rig.run(rig.t, &mut [&mut empty, &mut nul, &mut kept]);
        assert!(empty.closed && nul.closed && !kept.closed);
        assert!(rig.holder.ops.spawned.is_empty());
    }

    #[test]
    fn no_size_within_the_start_wait_ends_the_holder() {
        let mut rig = rig(RINGS);
        let mut client = rig.connect();
        client.send(wire::RUN, b"echo");
        assert!(!rig.run(rig.at(29_999), &mut [&mut client]));
        assert!(rig.turn(rig.at(30_000)));
        assert!(rig.holder.ops.spawned.is_empty());
    }

    #[test]
    fn a_connection_that_does_not_start_within_the_handshake_is_closed() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        let mut b = rig.connect();
        rig.run(rig.at(9_999), &mut [&mut a, &mut b]);
        assert!(!b.closed);
        rig.run(rig.at(10_000), &mut [&mut a, &mut b]);
        assert!(b.closed && !a.closed);
        assert_eq!(rig.holder.connections.len(), 1);
    }

    #[test]
    fn the_oldest_unstarted_connection_makes_room_for_a_ninth() {
        let mut rig = rig(RINGS);
        let mut clients: Vec<Client> = (0..PENDING + 1).map(|_| rig.connect()).collect();
        rig.run(rig.t, &mut clients.iter_mut().collect::<Vec<_>>());
        let closed: Vec<bool> = clients.iter().map(|client| client.closed).collect();
        assert_eq!(closed, [true, false, false, false, false, false, false, false, false]);
        assert!(clients[1..].iter().all(|client| matches!(client.pieces[..], [Piece::Hello(_)])));
    }

    #[test]
    fn a_ninth_started_client_is_closed() {
        let mut rig = rig(RINGS);
        let mut clients: Vec<Client> = (0..CLIENTS).map(|_| rig.started(rig.t, 80, 24)).collect();
        let mut ninth = rig.connect();
        rig.run(rig.t, &mut [&mut ninth]);
        ninth.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut clients.iter_mut().chain([&mut ninth]).collect::<Vec<_>>());
        assert!(ninth.closed);
        assert!(matches!(ninth.pieces[..], [Piece::Hello(Hello { attached: 8, .. })]));
        assert!(clients.iter().all(|client| !client.closed));
    }

    #[test]
    fn a_replay_is_preamble_history_then_the_queue_part() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        let main = b"one\r\n\x1b[?2004htwo\r\n\x1b[?1049h";
        let alternate = b"\x1b[Halternate screen";
        rig.holder.output(main);
        rig.holder.output(alternate);
        let mut client = rig.started_raw(80, 24);
        let tail = rig.holder.screen.tracker().modes().transition(&rig.holder.screen.entry().unwrap().1);
        let expected = [
            Piece::Replay(80, 24, preamble(&rig.holder)),
            Piece::Data([main.as_slice(), &tail, alternate].concat()),
            Piece::Replayed,
        ];
        assert_eq!(client.take()[1..], expected);

        rig.holder.output(b"\x1b[?1049lback\r\n");
        let mut client = rig.started_raw(80, 24);
        let pieces = client.take();
        let [_, Piece::Replay(80, 24, _), Piece::Data(data), Piece::Replayed] = &pieces[..] else {
            panic!("{pieces:?}")
        };
        assert!(data.starts_with(main) && data.ends_with(b"\x1b[?1049lback\r\n"));
        assert!(!contains(data, b"alternate screen"));
    }

    impl Rig {
        fn started_raw(&mut self, cols: u16, rows: u16) -> Client {
            let mut client = self.connect();
            client.send(wire::SIZE, &wire::size(cols, rows));
            self.run(self.t, &mut [&mut client]);
            client
        }
    }

    #[test]
    fn a_size_change_is_marked_where_it_happened() {
        let mut rig = self::rig(RINGS);
        rig.shell(80, 24);
        rig.holder.output(b"at 80\r\n");
        let mut a = rig.started(rig.t, 100, 30);
        rig.holder.output(b"at 100\r\n");
        rig.run(rig.t, &mut [&mut a]);
        let mut b = rig.started_raw(90, 20);
        let expected = [
            Piece::Replay(80, 24, preamble(&rig.holder)),
            Piece::Data(b"at 80\r\n".to_vec()),
            Piece::Resize(100, 30),
            Piece::Data(b"at 100\r\n".to_vec()),
            Piece::Resize(90, 20),
            Piece::Replayed,
        ];
        assert_eq!(b.take()[1..], expected);

        let mut rig = self::rig(RINGS);
        rig.shell(80, 24);
        rig.holder.output(b"main\r\n\x1b[?1049h\x1b[1;24rat 80x24");
        let mut a = rig.started(rig.t, 100, 30);
        rig.holder.output(b"at 100x30");
        rig.run(rig.t, &mut [&mut a]);
        let mut b = rig.started_raw(90, 20);
        let tail = rig.holder.screen.tracker().modes().transition(&rig.holder.screen.entry().unwrap().1);
        let expected = [
            Piece::Replay(80, 24, preamble(&rig.holder)),
            Piece::Data([b"main\r\n\x1b[?1049h".as_slice(), &tail, b"\x1b[1;24rat 80x24"].concat()),
            Piece::Resize(100, 30),
            Piece::Data(b"at 100x30".to_vec()),
            Piece::Resize(90, 20),
            Piece::Replayed,
        ];
        assert_eq!(b.take()[1..], expected);
    }

    #[test]
    fn alternate_bytes_written_before_a_resize_replay_at_their_own_size() {
        let mut rig = rig((QUEUE, 4096));
        rig.shell(80, 24);
        rig.holder.output(&vec![b'a'; 2 * SPACING as usize]);
        rig.holder.output(b"\x1b[?1049h");
        let entry = rig.holder.history.end();
        assert_eq!(
            rig.holder.screen.tracker().checkpoints().last().map(|(at, modes)| (at, modes.size())),
            Some((entry, (80, 24)))
        );
        rig.holder.output(b"A80");
        let mut a = rig.started(rig.t, 40, 24);
        rig.holder.output(b"B40");
        rig.run(rig.t, &mut [&mut a]);
        let mut b = rig.started_raw(40, 24);
        let tail = rig.holder.screen.tracker().modes().transition(&rig.holder.screen.entry().unwrap().1);
        let pieces = b.take();
        let expected = [
            Piece::Replay(40, 24, preamble(&rig.holder)),
            Piece::Resize(80, 24),
            Piece::Data([tail.as_slice(), b"A80"].concat()),
            Piece::Resize(40, 24),
            Piece::Data(b"B40".to_vec()),
            Piece::Replayed,
        ];
        assert_eq!(pieces[1..], expected);
    }

    #[test]
    fn size_records_stay_bounded_through_alternate_screen_output() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        rig.holder.output(b"main\r\n\x1b[?1049h");
        let mut a = rig.started(rig.t, 80, 24);
        for round in 0..300u16 {
            rig.holder.output(format!("\x1b[1;1Hround {round}").as_bytes());
            a.send(wire::SIZE, &wire::size(80 + round % 2, 24));
            rig.run(rig.t, &mut [&mut a]);
        }
        assert_eq!(rig.holder.sizes.len(), SIZES);
        let mut b = rig.started_raw(81, 24);
        assert_eq!(b.take().last(), Some(&Piece::Replayed));
    }

    #[test]
    fn alternate_screen_output_does_not_evict_the_history() {
        let mut rig = rig((64 << 10, 1 << 20));
        rig.shell(80, 24);
        let main: Vec<u8> = (0..200).flat_map(|line| format!("M{line:03}\r\n").into_bytes()).collect();
        rig.holder.output(&main);
        rig.holder.output(b"\x1b[?1049h\x1b[H\x1b[2J");
        for row in 0..(256 << 10) / 16 {
            rig.holder.output(format!("\x1b[{};1HX{row:010}", row % 20 + 1).as_bytes());
        }
        let client = rig.started_raw(80, 24);
        let data = client.data();
        assert!(data.starts_with(&main));
        assert!(contains(&data, b"\x1b[?1049h"));
        assert!(!contains(&data, b"X0"));
    }

    #[test]
    fn a_retained_alternate_entry_is_replayed_from_its_own_modes() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        let main = b"\x1b[?1hmain\r\n\x1b[?1049h".as_slice();
        let alternate = b"\x1b[?2004h\x1b[Hediting".as_slice();
        rig.holder.output(main);
        rig.holder.output(alternate);
        let (entry, at_entry) = rig.holder.screen.entry().cloned().unwrap();
        assert_eq!(entry, main.len() as u64);
        let client = rig.started_raw(80, 24);
        let tail = rig.holder.screen.tracker().modes().transition(&at_entry);
        assert_eq!(client.data(), [main, &tail, alternate].concat());
        assert_eq!(rig.holder.connections[0].position, rig.holder.queue.end());
    }

    #[test]
    fn an_evicted_alternate_entry_repaints_with_two_resizes() {
        for (rows, shorter) in [(24, 23), (1, 2)] {
            let mut rig = rig((64 << 10, 1 << 20));
            rig.shell(80, rows);
            rig.holder.output(b"main\r\n\x1b[?1049h");
            rig.holder.output(&vec![b'x'; 128 << 10]);
            let mut client = rig.started_raw(80, rows);
            let tail = rig.holder.screen.tracker().modes().transition(rig.holder.screen.modes());
            let data = client.data();
            assert!(data.ends_with(&[b"\x1b[?1049h".as_slice(), &tail].concat()));
            assert_eq!(rig.holder.ops.resized, [(80, shorter)]);
            rig.run(rig.at(99), &mut [&mut client]);
            assert_eq!(rig.holder.ops.resized, [(80, shorter)]);
            rig.run(rig.at(100), &mut [&mut client]);
            assert_eq!(rig.holder.ops.resized, [(80, shorter), (80, rows)]);
            let mut told = rig.connect();
            told.send(wire::SIZE, &wire::size(100, 30));
            rig.run(rig.at(200), &mut [&mut told]);
            assert_eq!(rig.holder.ops.resized, [(80, shorter), (80, rows), (100, 30)]);
        }
    }

    #[test]
    fn a_replay_the_queue_passes_starts_over() {
        let mut rig = rig((64 << 10, 1 << 20));
        rig.shell(80, 24);
        rig.holder.output(&lines(32 << 10));
        let mut client = rig.connect();
        client.send(wire::SIZE, &wire::size(80, 24));
        for _ in 0..3 {
            rig.turn(rig.t);
        }
        assert!(rig.holder.connections[0].replay.is_some());
        rig.holder.output(&lines(16 << 10));
        rig.run(rig.t, &mut [&mut client]);
        assert_eq!(client.count(|piece| matches!(piece, Piece::Replay(..))), 2);
        assert_eq!(client.count(|piece| *piece == Piece::Replayed), 1);
        assert_eq!(client.pieces.last(), Some(&Piece::Replayed));
        let last = client.pieces.iter().rposition(|piece| matches!(piece, Piece::Replay(..))).unwrap();
        let Piece::Replay(80, 24, preamble) = &client.pieces[last] else {
            panic!("not a replay")
        };
        assert_eq!(*preamble, self::preamble(&rig.holder));
        let replaced: Vec<u8> = client.pieces[last..]
            .iter()
            .filter_map(|piece| match piece {
                Piece::Data(data) => Some(data.as_slice()),
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        let all = [lines(32 << 10), lines(16 << 10)].concat();
        assert!(replaced.starts_with(b"line ") && all.ends_with(&replaced));
        assert!(replaced.len() as u64 >= rig.holder.history.end() - rig.holder.history.start() - 2 * SPACING);
    }

    #[test]
    fn a_same_size_from_a_started_client_signals_the_foreground_group() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        a.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.t, &mut [&mut a]);
        assert_eq!((rig.holder.ops.winched, rig.holder.ops.resized.len()), (1, 0));
        a.send(wire::SIZE, &wire::size(81, 24));
        rig.run(rig.t, &mut [&mut a]);
        assert_eq!((rig.holder.ops.winched, &rig.holder.ops.resized[..]), (1, &[(81, 24)][..]));
        assert!(a.take().is_empty());
    }

    fn held(rig: &mut Rig, ms: u64, data: &[u8], written: &mut usize) -> u64 {
        let now = rig.at(ms);
        let mut last = u64::MAX;
        for _ in 0..1000 {
            rig.pump(data, written);
            rig.turn(now);
            if rig.holder.queue.end() == last {
                return last;
            }
            last = rig.holder.queue.end();
        }
        panic!("the PTY was never held");
    }

    #[test]
    fn the_pty_is_read_only_while_started_clients_are_within_the_window() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        let mut a = rig.started(rig.t, 80, 24);
        let data = lines(64 << 10);
        let mut written = 0;
        let behind = held(&mut rig, 0, &data, &mut written) - rig.holder.connections[0].position;
        assert!((WINDOW..WINDOW + READ as u64).contains(&behind), "{behind}");
        assert!(written < data.len());
        for _ in 0..100_000 {
            rig.pump(&data, &mut written);
            rig.turn(rig.t);
            a.read();
            let behind = rig.holder.queue.end() - rig.holder.connections[0].position;
            assert!(behind < WINDOW + READ as u64, "{behind}");
            if a.data().len() == data.len() {
                break;
            }
        }
        assert_eq!(a.data(), data);
    }

    #[test]
    fn a_client_the_queue_passed_gets_a_new_replay() {
        let mut rig = rig((64 << 10, 1 << 20));
        rig.shell(80, 24);
        let mut a = rig.started(rig.t, 80, 24);
        let data = lines(32 << 10);
        let mut written = 0;
        held(&mut rig, 0, &data, &mut written);
        for _ in 0..10_000 {
            rig.pump(&data, &mut written);
            rig.turn(rig.at(6_000));
            if written == data.len() && rig.holder.queue.end() == data.len() as u64 {
                break;
            }
        }
        assert!(rig.holder.connections[0].position < rig.holder.queue.start());
        rig.run(rig.at(6_000), &mut [&mut a]);
        let replays = a.count(|piece| matches!(piece, Piece::Replay(..)));
        assert!(replays >= 1);
        assert_eq!(a.pieces.last(), Some(&Piece::Replayed));
        assert!(a.data().ends_with(&data[data.len() - 1000..]));
        rig.run(rig.at(12_000), &mut [&mut a]);
        assert_eq!(a.count(|piece| matches!(piece, Piece::Replay(..))), replays);
    }

    #[test]
    fn with_no_client_the_pty_is_always_read() {
        let mut rig = rig((64 << 10, 64 << 10));
        rig.shell(80, 24);
        let data = lines(128 << 10);
        let mut written = 0;
        for _ in 0..100_000 {
            rig.pump(&data, &mut written);
            rig.turn(rig.t);
            if rig.holder.queue.end() == data.len() as u64 {
                return;
            }
        }
        panic!("the PTY was held with no client");
    }

    #[test]
    fn a_reading_client_gets_every_byte_beside_a_stalled_one() {
        let mut rig = rig((256 << 10, 1 << 20));
        rig.shell(80, 24);
        let mut a = rig.started(rig.t, 80, 24);
        let _b = rig.started(rig.t, 80, 24);
        let data = lines(64 << 10);
        let mut written = 0;
        for step in 0..1_000_000u64 {
            rig.pump(&data, &mut written);
            rig.turn(rig.at(step * 10));
            a.read();
            if a.data().len() >= data.len() {
                break;
            }
        }
        assert_eq!(a.data(), data);
        assert_eq!(a.count(|piece| matches!(piece, Piece::Replay(..))), 0);
    }

    #[test]
    fn a_frame_over_the_limit_closes_only_that_connection() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        let mut b = rig.started(rig.t, 80, 24);
        (&b.stream).write_all(&[wire::INPUT, 0xff, 0xff, 0xff, 0xff, b'x']).unwrap();
        rig.run(rig.t, &mut [&mut a, &mut b]);
        assert!(b.closed && !a.closed);
        assert!(rig.holder.input.is_empty());
        rig.holder.output(b"still here");
        rig.run(rig.t, &mut [&mut a]);
        assert_eq!(a.take(), [Piece::Data(b"still here".to_vec())]);
    }

    #[test]
    fn sizes_of_zero_or_over_4096_are_ignored() {
        let mut rig = rig(RINGS);
        let mut client = rig.connect();
        for (cols, rows) in [(0, 0), (0, 24), (80, 0), (4097, 24), (80, 4097), (65535, 65535)] {
            client.send(wire::SIZE, &wire::size(cols, rows));
        }
        client.send(wire::SIZE, &[0, 80]);
        rig.run(rig.t, &mut [&mut client]);
        assert!(rig.holder.ops.spawned.is_empty() && !client.closed);
        client.send(wire::SIZE, &wire::size(4096, 4096));
        rig.run(rig.t, &mut [&mut client]);
        assert_eq!(rig.holder.ops.spawned, [(None, 4096, 4096)]);
        for (cols, rows) in [(0, 24), (4097, 24), (65535, 65535)] {
            client.send(wire::SIZE, &wire::size(cols, rows));
        }
        rig.run(rig.t, &mut [&mut client]);
        assert_eq!((rig.holder.ops.resized.len(), rig.holder.ops.winched), (0, 0));
        assert_eq!(rig.holder.size, Some((4096, 4096)));
    }

    fn flood(rig: &mut Rig) -> Vec<Client> {
        let clients: Vec<Client> = (0..CLIENTS).map(|_| rig.started(rig.t, 80, 24)).collect();
        let mut stream = Vec::new();
        for _ in 0..24 {
            wire::encode(wire::INPUT, &vec![b'k'; LIMIT], &mut stream);
        }
        let mut sent = vec![0; clients.len()];
        let mut highest = 0;
        for _ in 0..3000 {
            for (client, sent) in clients.iter().zip(&mut sent) {
                if let Ok(wrote) = (&client.stream).write(&stream[*sent..]) {
                    *sent += wrote;
                }
            }
            rig.turn(rig.t);
            assert!(rig.holder.input.len() <= INPUT_LIMIT, "{}", rig.holder.input.len());
            highest = highest.max(rig.holder.input.len());
        }
        assert!(highest + LIMIT + CHUNK > INPUT_LIMIT, "{highest}");
        clients
    }

    #[test]
    fn an_unstarted_connection_is_read_while_input_is_backed_up() {
        let mut rig = rig(RINGS);
        let _clients = flood(&mut rig);
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        for _ in 0..10 {
            rig.turn(rig.t);
            ender.read();
        }
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP]);
        assert!(!ender.closed);
    }

    #[test]
    fn an_unknown_kind_or_input_before_size_closes_that_connection() {
        let mut rig = rig(RINGS);
        let mut kept = rig.started(rig.t, 80, 24);
        let (mut input, mut unknown) = (rig.connect(), rig.connect());
        input.send(wire::INPUT, b"ls\r");
        unknown.send(99, b"");
        let mut started_unknown = rig.started(rig.t, 80, 24);
        started_unknown.send(wire::HELLO, b"");
        rig.run(rig.t, &mut [&mut kept, &mut input, &mut unknown, &mut started_unknown]);
        assert!(input.closed && unknown.closed && started_unknown.closed && !kept.closed);
        assert!(rig.holder.input.is_empty());
        kept.send(wire::INPUT, b"ls\r");
        rig.run(rig.t, &mut [&mut kept]);
        let mut typed = [0; 16];
        let read = (&rig.program).read(&mut typed).unwrap();
        assert_eq!(&typed[..read], b"ls\r");
    }

    #[test]
    fn a_connection_that_leaves_mid_frame_changes_nothing() {
        let mut rig = rig(RINGS);
        let mut client = rig.connect();
        let mut frame = Vec::new();
        wire::encode(wire::SIZE, &wire::size(80, 24), &mut frame);
        (&client.stream).write_all(&frame[..6]).unwrap();
        client.stream.shutdown(Shutdown::Write).unwrap();
        rig.run(rig.t, &mut [&mut client]);
        assert!(client.closed && rig.holder.connections.is_empty());
        assert!(rig.holder.ops.spawned.is_empty() && rig.holder.size.is_none());
    }

    #[test]
    fn an_exit_reaches_started_clients_after_the_remaining_output() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        let mut written = 0;
        rig.pump(b"before\r\n", &mut written);
        rig.run(rig.t, &mut [&mut a]);
        rig.signal_exit(3);
        let mut written = 0;
        rig.pump(b"after\r\n", &mut written);
        rig.program.shutdown(Shutdown::Write).unwrap();
        assert!(rig.run(rig.t, &mut [&mut a]));
        assert_eq!(a.take(), [Piece::Data(b"before\r\nafter\r\n".to_vec()), Piece::Exit(3)]);
        assert!(a.closed || rig.turn(rig.t));
    }

    #[test]
    fn the_final_drain_stops_at_its_byte_bound() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        let data = lines(16 << 10);
        let mut written = 0;
        rig.holder.exited(0);
        rig.turn(rig.t);
        let before = rig.holder.queue.end();
        for _ in 0..100_000 {
            rig.pump(&data[..data.len().min(written + 1000)], &mut written);
            if rig.turn(rig.t) {
                break;
            }
        }
        assert_eq!(rig.holder.queue.end() - before, DRAIN_BYTES as u64);
        assert!(rig.holder.exit.is_some() && written > DRAIN_BYTES);
    }

    #[test]
    fn end_hangs_up_then_kills_what_is_left_and_retires_reaps_and_answers_only_once_none_is_left() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        rig.holder.ops.alive = 2;
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        rig.run(rig.t, &mut [&mut a, &mut ender]);
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP]);
        let before = rig.holder.ops.reaps;
        rig.signal_exit(129);
        rig.holder.ops.alive = 1;
        rig.program.shutdown(Shutdown::Write).unwrap();
        rig.run(rig.at(1_000), &mut [&mut a, &mut ender]);
        (&rig.wake).write_all(b"x").unwrap();
        rig.run(rig.at(4_999), &mut [&mut a, &mut ender]);
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP]);
        assert!(rig.holder.exit.is_some());
        assert_eq!(rig.holder.reaped, Some(129));
        assert_eq!((rig.holder.ops.retired, rig.holder.ops.reaps), (0, before));
        assert!(!ender.closed && exits(&ender) == 0);
        rig.run(rig.at(5_000), &mut [&mut a, &mut ender]);
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP, libc::SIGKILL]);
        assert!(rig.run(rig.at(5_100), &mut [&mut a, &mut ender]));
        assert_eq!((rig.holder.ops.retired, rig.holder.ops.reaps), (1, before + 1));
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(129)]));
        assert_eq!(a.take(), [Piece::Exit(129)]);
    }

    #[test]
    fn expired_deadlines_do_not_wake_the_holder() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        rig.holder.pause = Some(rig.at(10));
        rig.turn(rig.at(20));
        assert_eq!(rig.holder.timeout(None), -1);

        rig.holder.ops.busy = true;
        rig.signal_exit(0);
        rig.program.shutdown(Shutdown::Write).unwrap();
        rig.run(rig.at(100), &mut []);
        assert!(rig.holder.exit.is_some() && !rig.holder.retired);
        rig.turn(rig.at(6_000));
        assert_eq!(rig.holder.timeout(None), 101);

        rig.holder.ops.alive = 1;
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        rig.run(rig.at(6_050), &mut [&mut ender]);
        rig.turn(rig.at(6_200));
        assert!(!rig.holder.ended());
        assert_eq!(rig.holder.timeout(None), 101);
    }

    fn visible(terminal: &rokan_term::session::Terminal) -> (Vec<String>, (u16, u16)) {
        terminal.scroll_to_bottom();
        let frame = terminal.acquire().unwrap();
        let cursor = frame.header().cursor;
        let text = frame.cells().iter().map(|cell| char::from_u32(cell.ch).unwrap_or('?')).collect::<String>();
        (
            text.as_bytes()
                .chunks(80)
                .map(|row| String::from_utf8_lossy(row).trim_end().to_owned())
                .collect(),
            (cursor.row, cursor.col),
        )
    }

    fn view(cols: u16, rows: u16) -> std::sync::Arc<rokan_term::session::Terminal> {
        use rokan_term::session::{TermSize, Terminal, outbound_channel};
        let (tx, _) = outbound_channel(1024);
        let size = TermSize {
            cols,
            rows,
            cell_width: 8,
            cell_height: 16,
        };
        Terminal::new(size, rokan_term::palette::Palette::default(), 1_000, tx, Box::new(|_| {}))
    }

    fn sized_to(terminal: &rokan_term::session::Terminal, (cols, rows): (u16, u16)) {
        let size = terminal.size();
        if (size.cols, size.rows) != (cols, rows) {
            terminal.resize(rokan_term::session::TermSize { cols, rows, ..size });
        }
    }

    #[test]
    fn a_size_round_trip_with_no_output_between_reaches_a_replay() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        let region = b"top\r\n\x1b[5;20r\x1b[24;1H";
        (&rig.program).write_all(region).unwrap();
        rig.run(rig.t, &mut [&mut a]);
        for cols in [100, 80] {
            a.send(wire::SIZE, &wire::size(cols, 24));
            rig.run(rig.t, &mut [&mut a]);
        }
        let lines: Vec<u8> = (0..40).flat_map(|line| format!("line {line}\r\n").into_bytes()).collect();
        (&rig.program).write_all(&lines).unwrap();
        rig.run(rig.t, &mut [&mut a]);

        let whole = view(80, 24);
        whole.feed(region);
        sized_to(&whole, (100, 24));
        sized_to(&whole, (80, 24));
        whole.feed(&lines);

        let mut b = rig.started_raw(80, 24);
        rig.run(rig.t, &mut [&mut a, &mut b]);
        let replayed = view(80, 24);
        for piece in b.take() {
            match piece {
                Piece::Replay(cols, rows, preamble) => {
                    sized_to(&replayed, (cols, rows));
                    replayed.feed(&[b"\x1bc".as_slice(), &preamble].concat());
                }
                Piece::Data(data) => replayed.feed(&data),
                Piece::Resize(cols, rows) => sized_to(&replayed, (cols, rows)),
                Piece::Replayed => sized_to(&replayed, (80, 24)),
                _ => {}
            }
        }
        assert_eq!(visible(&replayed), visible(&whole));
    }

    #[test]
    fn end_before_the_shell_started_answers_and_exits() {
        let mut rig = rig(RINGS);
        let mut other = rig.connect();
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        assert!(rig.run(rig.t, &mut [&mut other, &mut ender]));
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(0)]));
        assert!(other.closed && matches!(other.take()[..], [Piece::Hello(_)]));
        assert!(rig.holder.ops.spawned.is_empty() && rig.holder.ops.signals.is_empty());
    }

    #[test]
    fn an_end_whose_sender_left_before_it_was_read_is_dropped() {
        let mut rig = rig(RINGS);
        let ender = rig.connect();
        ender.send(wire::END, &[]);
        drop(ender);
        assert!(!rig.run(rig.t, &mut []));
        assert!(rig.holder.exit.is_none() && rig.holder.connections.is_empty());

        let mut a = rig.started(rig.t, 80, 24);
        assert_eq!(rig.holder.ops.spawned.len(), 1);
        let ender = rig.connect();
        ender.send(wire::END, &[]);
        drop(ender);
        rig.run(rig.at(100), &mut [&mut a]);
        assert!(rig.holder.ops.signals.is_empty() && rig.holder.ending.is_none());
        a.send(wire::INPUT, b"still here");
        rig.run(rig.at(200), &mut [&mut a]);
        let mut typed = [0; 10];
        (&rig.program).read_exact(&mut typed).unwrap();
        assert_eq!(&typed, b"still here");
        assert!(!a.closed && exits(&a) == 0);

        let ender = rig.connect();
        ender.send(wire::END, &[]);
        ender.send(wire::INPUT, b"trailing");
        drop(ender);
        rig.run(rig.at(300), &mut [&mut a]);
        assert!(rig.holder.ops.signals.is_empty() && rig.holder.ending.is_none());
    }

    #[test]
    fn an_end_whose_sender_shut_only_its_writing_side_is_answered() {
        {
            let mut rig = rig(RINGS);
            let mut ender = rig.connect();
            ender.send(wire::END, &[]);
            ender.stream.shutdown(Shutdown::Write).unwrap();
            assert!(rig.run(rig.t, &mut [&mut ender]));
            assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(0)]));
        }
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        ender.stream.shutdown(Shutdown::Write).unwrap();
        rig.run(rig.t, &mut [&mut a, &mut ender]);
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP]);
        rig.signal_exit(129);
        rig.program.shutdown(Shutdown::Write).unwrap();
        rig.run(rig.at(1_000), &mut [&mut a, &mut ender]);
        assert!(rig.run(rig.at(1_100), &mut [&mut a, &mut ender]));
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(129)]));
        assert_eq!(a.take(), [Piece::Exit(129)]);
    }

    fn listening(rig: &mut Rig) -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let path = directory.path().join("s.sock");
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        rig.holder.listener = Some(listener);
        (directory, path)
    }

    fn exits(client: &Client) -> usize {
        client.count(|piece| matches!(piece, Piece::Exit(_)))
    }

    #[test]
    fn end_goes_on_killing_while_a_process_survives_and_answers_only_once_none_is_left() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        rig.holder.ops.alive = 2;
        rig.holder.ops.survivors = 1;
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        rig.run(rig.t, &mut [&mut a, &mut ender]);
        rig.signal_exit(129);
        rig.program.shutdown(Shutdown::Write).unwrap();
        for ms in [5_000, 5_100, 5_200, 10_000, 20_000] {
            assert!(!rig.run(rig.at(ms), &mut [&mut a, &mut ender]));
        }
        let kills = rig.holder.ops.signals.iter().filter(|&&signal| signal == libc::SIGKILL).count();
        assert!(kills >= 4, "{kills}");
        assert_eq!((exits(&a), exits(&ender)), (0, 0));
        rig.holder.ops.survivors = 0;
        assert!(rig.run(rig.at(20_100), &mut [&mut a, &mut ender]));
        assert_eq!((exits(&a), exits(&ender)), (1, 1));
    }

    #[test]
    fn end_whose_scan_cannot_be_completed_is_never_answered() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        rig.holder.ops.blind = true;
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        rig.run(rig.t, &mut [&mut a, &mut ender]);
        rig.signal_exit(129);
        rig.program.shutdown(Shutdown::Write).unwrap();
        for ms in [100, 5_000, 5_100, 30_000] {
            assert!(!rig.run(rig.at(ms), &mut [&mut a, &mut ender]));
        }
        assert_eq!((exits(&a), exits(&ender)), (0, 0));
        rig.holder.ops.blind = false;
        assert!(rig.run(rig.at(30_100), &mut [&mut a, &mut ender]));
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(129)]));
    }

    #[test]
    fn a_connection_accepted_after_a_long_idle_poll_is_not_expired() {
        let mut rig = rig(RINGS);
        let (_directory, path) = listening(&mut rig);
        let mut client = Client::new(UnixStream::connect(&path).unwrap());
        let calls = std::cell::Cell::new(0);
        let late = rig.at(20_000);
        let t = rig.t;
        rig.holder
            .turn(
                || {
                    calls.set(calls.get() + 1);
                    if calls.get() == 1 { t } else { late }
                },
                false,
            )
            .unwrap();
        assert_eq!(rig.holder.connections.len(), 1);
        rig.run(rig.at(20_001), &mut [&mut client]);
        assert!(!client.closed && matches!(client.pieces[..], [Piece::Hello(_)]));
        assert_eq!(rig.holder.connections.len(), 1);
    }

    #[test]
    fn a_pass_accepts_a_bounded_number_of_connections() {
        let mut rig = rig(RINGS);
        let (_directory, path) = listening(&mut rig);
        rig.holder.ops.peer = UID + 1;
        let mut clients: Vec<Client> = (0..ACCEPTS + 4).map(|_| Client::new(UnixStream::connect(&path).unwrap())).collect();
        rig.turn(rig.t);
        let closed = |clients: &mut Vec<Client>| {
            clients
                .iter_mut()
                .filter_map(|client| {
                    client.read();
                    client.closed.then_some(())
                })
                .count()
        };
        assert_eq!(closed(&mut clients), ACCEPTS);
        rig.turn(rig.t);
        assert_eq!(closed(&mut clients), ACCEPTS + 4);
    }

    fn pump_frame(rig: &mut Rig, client: &Client, frame: &[u8]) {
        let mut sent = 0;
        for _ in 0..100_000 {
            if let Ok(wrote) = (&client.stream).write(&frame[sent..]) {
                sent += wrote;
            }
            rig.turn(rig.t);
            if sent == frame.len() {
                for _ in 0..16 {
                    rig.turn(rig.t);
                }
                return;
            }
        }
        panic!("the frame was never taken");
    }

    fn typed(rig: &mut Rig, total: usize) -> Vec<u8> {
        let (mut typed, mut chunk) = (Vec::new(), vec![0; 64 << 10]);
        for _ in 0..100_000 {
            rig.turn(rig.t);
            assert!(rig.holder.input.len() <= INPUT_LIMIT);
            if let Ok(read) = (&rig.program).read(&mut chunk) {
                typed.extend_from_slice(&chunk[..read]);
            }
            if typed.len() >= total {
                return typed;
            }
        }
        panic!("the input never reached the program");
    }

    fn fill(rig: &mut Rig, level: usize) -> usize {
        let mut filled = 0;
        loop {
            let topping = level - rig.holder.input.len();
            if topping == 0 {
                return filled;
            }
            filled += topping;
            rig.holder.input.extend(vec![b'0'; topping]);
            rig.turn(rig.t);
        }
    }

    #[test]
    fn input_frames_completed_together_are_held_to_the_cap_and_none_is_lost() {
        let mut rig = rig(RINGS);
        let mut clients = [rig.started(rig.t, 80, 24), rig.started(rig.t, 80, 24)];
        let mut frames = Vec::new();
        for key in *b"ab" {
            let mut frame = Vec::new();
            wire::encode(wire::INPUT, &vec![key; LIMIT], &mut frame);
            frames.push(frame);
        }
        for (client, frame) in clients.iter().zip(&frames) {
            pump_frame(&mut rig, client, &frame[..frame.len() - 1]);
        }
        let backlog = fill(&mut rig, INPUT_LIMIT - LIMIT);
        let mut last = frames[0][frames[0].len() - 1..].to_vec();
        wire::encode(wire::INPUT, &[b'z'; 100], &mut last);
        (&clients[0].stream).write_all(&last).unwrap();
        (&clients[1].stream).write_all(&frames[1][frames[1].len() - 1..]).unwrap();
        rig.turn(rig.t);
        assert_eq!(rig.holder.input.len(), INPUT_LIMIT);
        assert_eq!(rig.holder.connections[0].held.as_ref().map(Vec::len), Some(100));
        let typed = typed(&mut rig, backlog + 2 * LIMIT + 100);
        let expected = [vec![b'a'; LIMIT], vec![b'z'; 100], vec![b'b'; LIMIT]].concat();
        assert_eq!(typed.len(), backlog + expected.len());
        assert!(typed[backlog..] == expected[..]);
        for client in &mut clients {
            client.read();
            assert!(!client.closed);
        }
    }

    #[test]
    fn a_size_and_input_in_one_read_wait_for_room_at_the_cap() {
        let mut rig = rig(RINGS);
        rig.shell(80, 24);
        let client = rig.connect();
        rig.turn(rig.t);
        let backlog = fill(&mut rig, INPUT_LIMIT - 10);
        let mut stream = Vec::new();
        wire::encode(wire::SIZE, &wire::size(80, 24), &mut stream);
        wire::encode(wire::INPUT, &[b'k'; 100], &mut stream);
        (&client.stream).write_all(&stream).unwrap();
        rig.turn(rig.t);
        assert_eq!(rig.holder.input.len(), INPUT_LIMIT - 10);
        assert!(rig.holder.connections[0].started && rig.holder.connections[0].held.is_some());
        let typed = typed(&mut rig, backlog + 100);
        assert_eq!(typed.len(), backlog + 100);
        assert_eq!(&typed[backlog..], &[b'k'; 100]);
    }

    #[test]
    fn an_end_and_a_size_in_one_read_start_no_shell() {
        let mut rig = rig(RINGS);
        let mut ender = rig.connect();
        let mut stream = Vec::new();
        wire::encode(wire::END, &[], &mut stream);
        wire::encode(wire::SIZE, &wire::size(80, 24), &mut stream);
        (&ender.stream).write_all(&stream).unwrap();
        rig.run(rig.t, &mut [&mut ender]);
        assert!(rig.holder.ops.spawned.is_empty());
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(0)]));
    }

    #[test]
    fn end_during_the_drain_is_answered_after_its_own_ending_with_the_stored_code() {
        let mut rig = rig(RINGS);
        let mut a = rig.started(rig.t, 80, 24);
        rig.holder.ops.alive = 1;
        rig.signal_exit(3);
        rig.turn(rig.t);
        assert!(rig.holder.drain.is_some());
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        rig.run(rig.t, &mut [&mut a, &mut ender]);
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP]);
        rig.program.shutdown(Shutdown::Write).unwrap();
        assert!(!rig.run(rig.at(4_999), &mut [&mut a, &mut ender]));
        assert_eq!((exits(&a), exits(&ender)), (0, 0));
        assert!(rig.run(rig.at(5_000), &mut [&mut a, &mut ender]));
        assert_eq!(rig.holder.ops.signals, [libc::SIGHUP, libc::SIGKILL]);
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(3)]));
        assert_eq!(a.take(), [Piece::Exit(3)]);
    }

    #[test]
    fn the_socket_is_retired_before_lingering_and_control_is_served_while_the_lock_is_taken() {
        let mut rig = rig(RINGS);
        let (_directory, _path) = listening(&mut rig);
        rig.holder.ops.busy = true;
        let mut a = rig.started(rig.t, 80, 24);
        rig.signal_exit(3);
        rig.program.shutdown(Shutdown::Write).unwrap();
        rig.run(rig.t, &mut [&mut a]);
        assert_eq!(a.take(), [Piece::Exit(3)]);
        assert!(rig.holder.ops.retired >= 1 && rig.holder.listener.is_some());
        let mut ender = rig.connect();
        ender.send(wire::END, &[]);
        assert!(!rig.run(rig.at(6_000), &mut [&mut a, &mut ender]));
        assert!(!rig.run(rig.at(20_000), &mut [&mut a, &mut ender]));
        assert!(matches!(ender.take()[..], [Piece::Hello(_), Piece::Exit(3)]));
        assert!(rig.holder.ops.retired >= 3);
        rig.holder.ops.busy = false;
        assert!(rig.run(rig.at(20_100), &mut [&mut a, &mut ender]));
        assert!(rig.holder.listener.is_none());
    }

    #[test]
    fn a_repaint_under_way_is_not_restarted_by_another_replay_and_a_real_resize_cancels_it() {
        let mut rig = rig((64 << 10, 1 << 20));
        rig.shell(80, 24);
        rig.holder.output(b"main\r\n\x1b[?1049h");
        rig.holder.output(&vec![b'x'; 128 << 10]);
        let mut a = rig.started_raw(80, 24);
        assert_eq!(rig.holder.ops.resized, [(80, 23)]);
        let mut b = rig.connect();
        b.send(wire::SIZE, &wire::size(80, 24));
        rig.run(rig.at(50), &mut [&mut a, &mut b]);
        assert_eq!(rig.holder.ops.resized, [(80, 23)]);
        rig.run(rig.at(100), &mut [&mut a, &mut b]);
        assert_eq!(rig.holder.ops.resized, [(80, 23), (80, 24)]);

        let mut c = rig.started_raw(80, 24);
        assert_eq!(rig.holder.ops.resized[2..], [(80, 23)]);
        a.send(wire::SIZE, &wire::size(100, 30));
        rig.run(rig.at(50), &mut [&mut a, &mut b, &mut c]);
        rig.run(rig.at(1_000), &mut [&mut a, &mut b, &mut c]);
        assert_eq!(rig.holder.ops.resized[2..], [(80, 23), (100, 30)]);
    }

    #[test]
    fn a_process_is_a_member_by_the_fields_after_the_last_parenthesis() {
        let stat = |name: &[u8], state: &[u8], session: &[u8]| [b"77 (", name, b") ", state, b" 1 2 ", session, b" 0 0"].concat();
        assert_eq!(member(&stat(b"sh", b"S", b"50"), 77, 50), Some(true));
        assert_eq!(member(&stat(b"a) S 1 2 50 (b", b"S", b"9"), 77, 50), Some(false));
        assert_eq!(member(&stat(b"a) S 1 2 9 (b", b"S", b"50"), 77, 50), Some(true));
        assert_eq!(member(&stat(b"\xff\xfe", b"R", b"50"), 77, 50), Some(true));
        assert_eq!(member(&stat(b"sh", b"Z", b"50"), 77, 50), Some(false));
        assert_eq!(member(&stat(b"sh", b"S", b"9"), 50, 50), Some(true));
        assert_eq!(member(&stat(b"sh", b"S", b"9"), 77, 50), Some(false));
        assert_eq!(member(b"77 (sh", 77, 50), None);
        assert_eq!(member(b"77 (sh) S 1", 77, 50), None);
    }
}
