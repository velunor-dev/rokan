//! Local PTY sessions driven by one I/O thread.
//! On Windows the child wait can beat the reader worker. Close the job and ConPTY
//! on another thread and wait for the worker to deliver the remaining bytes and EOF.
//! Shutdown wakes the same poller and interrupts the bounded wait.
//!
//! Wake once after installing the waker to catch earlier input. Keep reading output and
//! checking current size and closure even with a full write queue. Resize and close can
//! otherwise wait behind blocked input. The local limit can be exceeded by one message.
//!
//! On hangup remove only the PTY from polling since Linux repeats EPOLLHUP. Keep the child
//! signal pipe. Bound exit draining because descendants can keep the slave open and writing.
//! Publish the final synchronized output before ChildExit. On macOS the controlling terminal is
//! revoked at leader exit, so test drain limits directly.
//!
//! On Unix dropping the upstream `Pty` bounds child shutdown to about 1.5 s plus current I/O and
//! parsing. A detached thread reaps a surviving child (see UPSTREAM.md).

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use log::error;
use polling::{Event, Events, PollMode, Poller};

use crate::event::WindowSize;
use crate::session::{Action, Outbound, OutboundRx, TermEvent, TermSize, Terminal, TryRecv};
use crate::tty::{self, ChildEvent, EventedPty, EventedReadWrite, Options, Pty, READ_BUFFER_SIZE, Shell};

const WRITE_LIMIT: usize = 0x10_0000;
const EXIT_DRAIN_BYTES: usize = 0x80_0000;
const EXIT_DRAIN_TIME: Duration = Duration::from_secs(1);

pub struct LocalPty {
    poller: Arc<Poller>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl LocalPty {
    pub fn spawn(
        terminal: Arc<Terminal>,
        outbound: OutboundRx,
        shell: Option<(String, Vec<String>)>,
        working_dir: Option<PathBuf>,
        env: Vec<(String, String)>,
    ) -> io::Result<LocalPty> {
        let defaults = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")].map(|(key, value)| (key.to_owned(), value.to_owned()));
        let options = Options {
            shell: shell.map(|(program, args)| Shell::new(program, args)),
            working_directory: working_dir,
            env: defaults.into_iter().chain(env).collect(),
            #[cfg(windows)]
            escape_args: true,
            ..Options::default()
        };
        let mut pty = tty::new(&options, window_size(terminal.size()), 0)?;
        let poller = Arc::new(Poller::new()?);
        unsafe { pty.register(&poller, Event::readable(tty::PTY_READ_WRITE_TOKEN), PollMode::Level)? };
        let waker = poller.clone();
        outbound.set_waker(Box::new(move || {
            let _ = waker.notify();
        }));
        poller.notify()?;
        let stop = Arc::new(AtomicBool::new(false));
        let io = Io {
            pty,
            poller: poller.clone(),
            terminal,
            outbound,
            stop: stop.clone(),
            writable: false,
            hung_up: false,
            writes: VecDeque::new(),
            written: 0,
            pending: 0,
        };
        let thread = thread::Builder::new().name("rokan-pty".into()).spawn(move || io.run())?;
        Ok(LocalPty { poller, stop, thread })
    }

    pub fn shutdown(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.poller.notify();
        let _ = self.thread.join();
    }
}

fn drain(stop: &AtomicBool, mut wait: Option<(&Poller, &mut Events)>, mut read: impl FnMut() -> Option<usize>) {
    let deadline = Instant::now() + EXIT_DRAIN_TIME;
    let mut drained = 0;
    while drained < EXIT_DRAIN_BYTES && Instant::now() < deadline && !stop.load(Ordering::SeqCst) {
        match read() {
            Some(0) => {
                let Some((poller, events)) = wait.as_mut() else { return };
                events.clear();
                if let Err(err) = poller.wait(events, Some(deadline.saturating_duration_since(Instant::now())))
                    && err.kind() != ErrorKind::Interrupted
                {
                    error!("PTY exit wait failed: {err}");
                    return;
                }
            }
            Some(n) => drained += n,
            None => return,
        }
    }
}

fn window_size(size: TermSize) -> WindowSize {
    WindowSize {
        num_lines: size.rows,
        num_cols: size.cols,
        cell_width: size.cell_width,
        cell_height: size.cell_height,
    }
}

struct Io {
    pty: Pty,
    poller: Arc<Poller>,
    terminal: Arc<Terminal>,
    outbound: OutboundRx,
    stop: Arc<AtomicBool>,
    writable: bool,
    hung_up: bool,
    writes: VecDeque<Vec<u8>>,
    written: usize,
    pending: usize,
}

impl Io {
    fn run(mut self) {
        if let Err(err) = self.poll() {
            error!("PTY event loop error: {err}");
        }
        let _ = self.pty.deregister(&self.poller);
    }

    fn poll(&mut self) -> io::Result<()> {
        let mut events = Events::new();
        let mut buf = vec![0; READ_BUFFER_SIZE];
        loop {
            events.clear();
            match self.poller.wait(&mut events, None) {
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                result => result?,
            };
            if self.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let mut exit = None;
            for event in events.iter() {
                match event.key {
                    tty::PTY_CHILD_EVENT_TOKEN => {
                        if let Some(ChildEvent::Exited(status)) = self.pty.next_child_event() {
                            exit = Some(status.and_then(|status| status.code()));
                        }
                    }
                    tty::PTY_READ_WRITE_TOKEN => {
                        if event.readable && self.read(&mut buf).is_none() {
                            self.hang_up()?;
                        }
                        if event.writable && !self.hung_up {
                            self.write();
                        }
                    }
                    _ => (),
                }
            }
            if let Some(code) = exit {
                self.outbound.close();
                let stop = self.stop.clone();
                #[cfg(windows)]
                let poller = self.poller.clone();
                #[cfg(windows)]
                let wait = match self.pty.close_console() {
                    Ok(()) => Some((poller.as_ref(), &mut events)),
                    Err(err) => {
                        error!("PTY close worker failed: {err}");
                        None
                    }
                };
                #[cfg(unix)]
                let wait = None;
                drain(&stop, wait, || self.read(&mut buf));
                self.terminal.finish_output();
                self.terminal.dispatch(vec![Action::Emit(TermEvent::ChildExit(code))]);
                return Ok(());
            }
            if !self.hung_up && !self.take_outbound() {
                return Ok(());
            }
            let writable = !self.writes.is_empty();
            if writable != self.writable && !self.hung_up {
                self.writable = writable;
                let interest = if writable { Event::all } else { Event::readable };
                self.pty.reregister(&self.poller, interest(tty::PTY_READ_WRITE_TOKEN), PollMode::Level)?;
            }
        }
    }

    fn take_outbound(&mut self) -> bool {
        while self.pending < WRITE_LIMIT {
            match self.outbound.try_recv() {
                TryRecv::Msg(Outbound::Bytes(bytes) | Outbound::Text(bytes)) => {
                    self.pending += bytes.len();
                    self.writes.push_back(bytes);
                }
                TryRecv::Msg(Outbound::Resize(size)) => self.resize(size),
                TryRecv::Empty => return true,
                TryRecv::Closed => return false,
            }
        }
        self.resize(self.terminal.size());
        !self.terminal.is_closed()
    }

    fn resize(&self, size: TermSize) {
        if let Err(err) = self.pty.resize(window_size(size)) {
            error!("PTY resize failed: {err}");
        }
    }

    fn hang_up(&mut self) -> io::Result<()> {
        self.hung_up = true;
        self.outbound.close();
        self.clear_writes();
        #[cfg(unix)]
        self.poller.delete(self.pty.file())?;
        #[cfg(windows)]
        self.pty.deregister_pipes();
        Ok(())
    }

    fn clear_writes(&mut self) {
        self.writes.clear();
        self.written = 0;
        self.pending = 0;
    }

    fn read(&mut self, buf: &mut [u8]) -> Option<usize> {
        let result = loop {
            match self.pty.reader().read(buf) {
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                result => break result,
            }
        };
        match result {
            Ok(0) => None,
            Ok(n) => {
                self.terminal.feed(&buf[..n]);
                Some(n)
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => Some(0),
            Err(err) => {
                #[cfg(unix)]
                if err.raw_os_error() == Some(libc::EIO) {
                    return None;
                }
                error!("PTY read failed: {err}");
                None
            }
        }
    }

    fn write(&mut self) {
        while let Some(bytes) = self.writes.front() {
            match self.pty.writer().write(&bytes[self.written..]) {
                Ok(n) => {
                    self.written += n;
                    self.pending -= n;
                    if self.written == bytes.len() {
                        self.writes.pop_front();
                        self.written = 0;
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => (),
                Err(err) if err.kind() == ErrorKind::WouldBlock => return,
                Err(err) => {
                    error!("PTY write failed, dropping pending input: {err}");
                    self.clear_writes();
                    return;
                }
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex, OnceLock, Weak};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::ffi::{into_raw, rokan_term_release, rokan_term_resize};
    use crate::frame::Frame;
    use crate::input::{Key, KeyEvent, KeyLocation, KeyState, Mods};
    use crate::palette::Palette;
    use crate::session::{TermEvent, TermSize, Terminal, outbound_channel};

    const SIZE: TermSize = TermSize {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };

    type Exit = Arc<Mutex<Option<(Option<i32>, String)>>>;

    struct Session {
        terminal: Arc<Terminal>,
        pty: LocalPty,
        exit: Exit,
        title: Arc<Mutex<Option<String>>>,
    }

    fn spawn(program: &str, args: &[&str]) -> Session {
        let slot: Arc<OnceLock<Weak<Terminal>>> = Arc::default();
        let exit: Exit = Arc::default();
        let title: Arc<Mutex<Option<String>>> = Arc::default();
        let (weak, sink, title_sink) = (slot.clone(), exit.clone(), title.clone());
        let (tx, rx) = outbound_channel(64);
        let callback = move |event| match event {
            TermEvent::ChildExit(code) => {
                let frame = weak.get().and_then(Weak::upgrade).and_then(|terminal| terminal.acquire());
                *sink.lock().unwrap() = Some((code, frame.map(|frame| screen(&frame)).unwrap_or_default()));
            }
            TermEvent::Title(text) => *title_sink.lock().unwrap() = Some(text),
            _ => (),
        };
        let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(callback));
        slot.set(Arc::downgrade(&terminal)).unwrap();
        let shell = Some((program.to_owned(), args.iter().map(|arg| arg.to_string()).collect()));
        let pty = LocalPty::spawn(terminal.clone(), rx, shell, None, Vec::new()).unwrap();
        Session { terminal, pty, exit, title }
    }

    fn screen(frame: &Frame) -> String {
        let cols = usize::from(frame.header().cols);
        let rows: Vec<String> = frame
            .cells
            .chunks(cols)
            .map(|row| row.iter().map(|cell| char::from_u32(cell.ch).unwrap_or(' ')).collect())
            .collect();
        rows.join("\n")
    }

    fn current(terminal: &Terminal) -> String {
        screen(&terminal.acquire().unwrap())
    }

    fn wait_for(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(5), "condition not reached within 5 s");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn exited(session: &Session) -> (Option<i32>, String) {
        wait_for(|| session.exit.lock().unwrap().is_some());
        session.exit.lock().unwrap().clone().unwrap()
    }

    #[test]
    fn pty_output_then_exit() {
        for (script, status, text) in [("printf rokan-ok; exit 3", 3, "rokan-ok"), (r#"printf "\033[?2026htail"; exit 0"#, 0, "tail")] {
            println!("{script}");
            let session = spawn("/bin/sh", &["-c", script]);
            let (code, screen) = exited(&session);
            assert_eq!(code, Some(status), "{script}");
            assert!(screen.contains(text), "{script}: {screen}");
            session.pty.shutdown();
        }
    }

    #[test]
    fn pty_keyboard_reaches_shell() {
        let session = spawn("/bin/cat", &[]);
        let p = Key::Character("p".into());
        let event = KeyEvent {
            key: p.clone(),
            location: KeyLocation::Standard,
            mods: Mods::empty(),
            state: KeyState::Pressed,
            repeat: false,
            text: Some("p".into()),
            key_without_mods: p,
        };
        assert!(session.terminal.key(&event));
        assert!(session.terminal.text("ing\r"));
        wait_for(|| current(&session.terminal).matches("ping").count() == 2);
        session.pty.shutdown();
    }

    #[test]
    fn pty_parser_reply_reaches_child() {
        let script = r#"stty raw -echo; printf "\033[6n"; dd bs=1 count=6 2>/dev/null | od -An -tx1"#;
        let session = spawn("/bin/sh", &["-c", script]);
        let words = || current(&session.terminal).split_whitespace().collect::<Vec<_>>().join(" ");
        wait_for(|| words().contains("1b 5b 31 3b 31 52"));
        session.pty.shutdown();
    }

    #[test]
    fn pty_resize_reaches_child() {
        let script = r#"trap "stty size" WINCH; printf ready; while :; do sleep 0.05; done"#;
        let session = spawn("/bin/sh", &["-c", script]);
        wait_for(|| current(&session.terminal).contains("ready"));
        let t = into_raw(session.terminal.clone());
        unsafe {
            rokan_term_resize(t, 100, 30, 8, 16);
            rokan_term_release(t);
        }
        wait_for(|| current(&session.terminal).contains("30 100"));
        session.pty.shutdown();
    }

    #[test]
    fn pty_input_backlog_is_bounded() {
        const CHUNK: usize = 0x4000;
        let limit = WRITE_LIMIT + 65 * CHUNK + 0x10_0000;
        let script = r#"stty raw -echo; trap "stty size" WINCH; printf ready; while :; do sleep 0.05; done"#;
        let session = spawn("/bin/sh", &["-c", script]);
        wait_for(|| current(&session.terminal).contains("ready"));
        let chunk = "a".repeat(CHUNK);
        let (mut accepted, mut refused) = (0, 0);
        while refused < 200 {
            if session.terminal.paste(&chunk) {
                accepted += CHUNK;
                refused = 0;
                assert!(accepted <= limit, "{accepted} bytes accepted");
            } else {
                refused += 1;
                thread::sleep(Duration::from_millis(1));
            }
        }
        let t = into_raw(session.terminal.clone());
        unsafe {
            rokan_term_resize(t, 100, 30, 8, 16);
            rokan_term_release(t);
        }
        wait_for(|| current(&session.terminal).contains("30 100"));
        session.terminal.close();
        wait_for(|| session.pty.thread.is_finished());
        session.pty.shutdown();
    }

    fn shuts_down_within_2s(session: Session) {
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            session.pty.shutdown();
            done_tx.send(()).unwrap();
        });
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(2)), Ok(()));
    }

    #[test]
    fn pty_exit_with_writing_descendant_is_bounded() {
        let session = spawn("/bin/sh", &["-c", r#"trap "" HUP; for i in 1 2 3 4; do yes & done; sleep 0.2; exit 0"#]);
        let start = Instant::now();
        let (code, _) = exited(&session);
        eprintln!("exit after {:?}", start.elapsed());
        assert_eq!(code, Some(0));
        shuts_down_within_2s(session);
        eprintln!("shutdown after {:?}", start.elapsed());
    }

    #[test]
    fn pty_exit_with_writing_descendant() {
        let script = r#"(while :; do echo x; done) & printf "\033]2;%s\007" $!; exit 0"#;
        let session = spawn("/bin/sh", &["-c", script]);
        let (code, _) = exited(&session);
        assert_eq!(code, Some(0));
        wait_for(|| session.title.lock().unwrap().is_some());
        let pid: libc::pid_t = session.title.lock().unwrap().clone().unwrap().parse().unwrap();
        shuts_down_within_2s(session);
        wait_for(|| unsafe { libc::kill(pid, 0) } != 0);
    }

    fn drained(mut read: impl FnMut(&AtomicBool) -> Option<usize> + Send + 'static) -> usize {
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let stop = AtomicBool::new(false);
            let mut bytes = 0;
            drain(&stop, None, || {
                let n = read(&stop);
                bytes += n.unwrap_or(0);
                n
            });
            done_tx.send(bytes).unwrap();
        });
        done_rx.recv_timeout(Duration::from_secs(2)).expect("drain did not end within 2 s")
    }

    #[test]
    fn exit_drain_waits_for_late_output() {
        let (tx, rx) = mpsc::channel();
        let (release, delayed) = mpsc::channel();
        let poller = Arc::new(Poller::new().unwrap());
        let wake = poller.clone();
        let worker = thread::spawn(move || {
            delayed.recv().unwrap();
            tx.send(b"END").unwrap();
            drop(tx);
            wake.notify().unwrap();
        });
        let mut output = Vec::new();
        let mut release = Some(release);
        drain(&AtomicBool::new(false), Some((&poller, &mut Events::new())), || match rx.try_recv() {
            Ok(bytes) => {
                output.extend_from_slice(bytes);
                Some(bytes.len())
            }
            Err(mpsc::TryRecvError::Empty) => {
                if let Some(tx) = release.take() {
                    tx.send(()).unwrap();
                }
                Some(0)
            }
            Err(mpsc::TryRecvError::Disconnected) => None,
        });
        worker.join().unwrap();
        assert_eq!(output, b"END");
    }

    #[test]
    fn exit_drain_stops_at_byte_budget() {
        let bytes = drained(|_| Some(READ_BUFFER_SIZE));
        assert!((EXIT_DRAIN_BYTES..EXIT_DRAIN_BYTES + READ_BUFFER_SIZE).contains(&bytes), "{bytes}");
    }

    #[test]
    fn exit_drain_stops_at_time_budget() {
        let start = Instant::now();
        let bytes = drained(|_| {
            thread::sleep(Duration::from_millis(10));
            Some(1)
        });
        assert!(start.elapsed() >= EXIT_DRAIN_TIME, "{:?}", start.elapsed());
        assert!(bytes <= 100, "{bytes}");
    }

    #[test]
    fn exit_drain_stops_on_shutdown() {
        let bytes = drained(|stop| {
            stop.store(true, Ordering::SeqCst);
            Some(1)
        });
        assert_eq!(bytes, 1);
    }

    #[test]
    fn pty_input_refused_after_exit() {
        let session = spawn("/bin/sh", &["-c", "printf rokan-done; exit 0"]);
        exited(&session);
        assert!(!session.terminal.paste("late"));
        assert!(!session.terminal.text("late"));
        assert!(current(&session.terminal).contains("rokan-done"));
        session.pty.shutdown();
        assert!(current(&session.terminal).contains("rokan-done"));
    }

    #[test]
    fn pty_shutdown_kills_child() {
        shuts_down_within_2s(spawn("/bin/sleep", &["60"]));
    }

    #[test]
    fn pty_shutdown_kills_child_ignoring_hangup() {
        let session = spawn("/bin/sh", &["-c", r#"trap "" HUP; printf ready; while :; do sleep 0.05; done"#]);
        wait_for(|| current(&session.terminal).contains("ready"));
        shuts_down_within_2s(session);
    }
}
