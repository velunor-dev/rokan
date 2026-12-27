//! Terminal parser, immutable viewport frames and outbound channel. Transcode only `Text`.
//! Protocol reports and replies use `Bytes`. A full queue drops parser replies.
//!
//! Lock order is terminal then frame slot or channel, and close then frame waker then slot.
//! Never acquire the terminal under the channel or flush state lock. Update the latest resize
//! under the terminal lock to keep it ordered with the grid. Dispatch events and outbound wakes
//! after unlocking. Drop replaced wakers outside their locks since captures may own the last
//! Terminal.
//!
//! Acquire records its generation under the slot lock. Only claim Wakeup for `g > acquired` when
//! `notified <= acquired`, so a delayed wake cannot steal the next notification. Never refill a
//! closed slot. Close serializes without waiting on the parser. Work past the closed check can
//! finish concurrently. The close lock permits reentry from an outbound waker. Frame wakers run
//! under their own lock, including the final close notification, and must never reenter.
//! Clearing one waits for any call in progress.
//!
//! A failed flush thread start leaves a closed terminal for the session's failure view.
//! The flush thread substitutes for the upstream event loop's sync timeout. Finish pending
//! output before ChildExit and reset the parser on source replacement to isolate incomplete
//! sequences. Saturate pixel extents before upstream multiplies in u16. Receivers must sanitize
//! notification text and validate OSC 7. Command events do not identify a cursor position.
//!
//! Replay rebuilds the grid behind the last visible frame. Suppress publishing, grid
//! interaction and external effects such as replies and clipboard writes. Receivers distinguish
//! historical titles, directories and command events by Replay(true/false). RIS leaves color
//! overrides and silently resets the title. Bound recorded sizes per axis since rows grow at
//! the old width and history stores full rows. Never send recorded sizes upstream. Restore the
//! window size at End but keep the parser so live bytes can complete a split sequence.
//!
//! After next_shell the output that follows reset_parser belongs to another shell: leave the modes of the old one and
//! write the note under the terminal lock, so that no output comes before it. Until then the old shell may still write.
//! The note must not use the terminal. A replay drops it.

use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard, ReentrantMutex};

use crate::event::{Event, EventListener, WindowSize};
use crate::frame::Frame;
use crate::grid::Dimensions;
use crate::input::Mouse;
use crate::interact::Search;
use crate::palette::Palette;
use crate::sync::FairMutex;
use crate::term::search::RegexSearch;
use crate::term::{ClipboardType, Config, MIN_COLUMNS, MIN_SCREEN_LINES, Term};
use crate::thread::spawn_named;
use crate::vte::ansi::{NamedColor, Processor};

pub(crate) const PUBLISH_INTERVAL: Duration = Duration::from_millis(4);
const REPLAY_RESET: &[u8] = b"\x1bc\x1b]104\x07\x1b]110\x07\x1b]111\x07\x1b]112\x07";
const COLOR_RESET: &[u8] = REPLAY_RESET.split_at(2).1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl TermSize {
    pub fn fit(width: f64, height: f64, padding: f64, scale: f64, cell_width: f64, cell_height: f64) -> Option<Self> {
        let cell_width = (cell_width * scale).round();
        let cell_height = (cell_height * scale).round();
        if !(width > 0.0 && height > 0.0 && scale > 0.0 && cell_width > 0.0 && cell_height > 0.0) || padding.is_nan() {
            return None;
        }
        let pixels = |points: f64| ((points - 2.0 * padding) * scale).trunc();
        Some(
            Self {
                cols: (pixels(width) / cell_width) as u16,
                rows: (pixels(height) / cell_height) as u16,
                cell_width: cell_width as u16,
                cell_height: cell_height as u16,
            }
            .clamped(),
        )
    }

    fn clamped(self) -> Self {
        Self {
            cols: self.cols.max(MIN_COLUMNS as u16),
            rows: self.rows.max(MIN_SCREEN_LINES as u16),
            ..self
        }
    }
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.rows.into()
    }

    fn columns(&self) -> usize {
        self.cols.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermEvent {
    Wakeup,
    Title(String),
    ResetTitle,
    Bell,
    Replay(bool),
    ClipboardStore(String),
    ChildExit(Option<i32>),
    Notify { title: Option<String>, body: String },
    CommandStart,
    CommandEnd(Option<i32>),
    WorkingDirectory(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outbound {
    Bytes(Vec<u8>),
    Text(Vec<u8>),
    Resize(TermSize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replay {
    Begin { cols: u16, rows: u16 },
    Resize { cols: u16, rows: u16 },
    End,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TryRecv {
    Msg(Outbound),
    Empty,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    Full,
    Closed,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SendError::Full => "outbound queue is full",
            SendError::Closed => "outbound channel is closed",
        })
    }
}

impl std::error::Error for SendError {}

#[derive(Default)]
struct ChannelState {
    queue: VecDeque<Outbound>,
    size: Option<TermSize>,
    closed: bool,
    waker: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ChannelState {
    fn take(&mut self) -> TryRecv {
        if let Some(size) = self.size.take() {
            TryRecv::Msg(Outbound::Resize(size))
        } else if let Some(msg) = self.queue.pop_front() {
            TryRecv::Msg(msg)
        } else if self.closed {
            TryRecv::Closed
        } else {
            TryRecv::Empty
        }
    }
}

struct Channel {
    state: Mutex<ChannelState>,
    ready: Condvar,
    capacity: usize,
}

impl Channel {
    fn change(&self, change: impl FnOnce(&mut ChannelState) -> Result<(), SendError>) -> Result<Wake<'_>, SendError> {
        let mut state = self.state.lock();
        change(&mut state)?;
        Ok(Wake {
            channel: self,
            waker: state.waker.clone(),
        })
    }
}

struct Wake<'a> {
    channel: &'a Channel,
    waker: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Wake<'_> {
    fn run(self) {
        self.channel.ready.notify_all();
        if let Some(waker) = self.waker {
            waker();
        }
    }
}

pub struct OutboundTx(Arc<Channel>);

pub struct OutboundRx(Arc<Channel>);

pub fn outbound_channel(capacity: usize) -> (OutboundTx, OutboundRx) {
    let channel = Arc::new(Channel {
        state: Mutex::default(),
        ready: Condvar::new(),
        capacity,
    });
    (OutboundTx(channel.clone()), OutboundRx(channel))
}

impl OutboundTx {
    fn send(&self, msg: Outbound) -> Result<(), SendError> {
        self.stage(msg).map(Wake::run)
    }

    fn stage(&self, msg: Outbound) -> Result<Wake<'_>, SendError> {
        self.0.change(|state| match msg {
            _ if state.closed => Err(SendError::Closed),
            Outbound::Resize(size) => {
                state.size = Some(size);
                Ok(())
            }
            _ if state.queue.len() >= self.0.capacity => Err(SendError::Full),
            msg => {
                state.queue.push_back(msg);
                Ok(())
            }
        })
    }

    fn close(&self) {
        let staged = self.0.change(|state| {
            if state.closed {
                return Err(SendError::Closed);
            }
            state.closed = true;
            Ok(())
        });
        if let Ok(wake) = staged {
            wake.run();
        }
    }
}

impl Drop for OutboundTx {
    fn drop(&mut self) {
        self.close();
    }
}

impl OutboundRx {
    pub fn recv(&self) -> Option<Outbound> {
        let mut state = self.0.state.lock();
        loop {
            match state.take() {
                TryRecv::Msg(msg) => return Some(msg),
                TryRecv::Closed => return None,
                TryRecv::Empty => self.0.ready.wait(&mut state),
            }
        }
    }

    pub fn try_recv(&self) -> TryRecv {
        self.0.state.lock().take()
    }

    pub fn set_waker(&self, waker: Box<dyn Fn() + Send + Sync>) {
        let old = self.0.state.lock().waker.replace(waker.into());
        drop(old);
    }

    pub fn close(&self) {
        let (queue, waker) = {
            let mut state = self.0.state.lock();
            state.closed = true;
            state.size = None;
            (std::mem::take(&mut state.queue), state.waker.take())
        };
        self.0.ready.notify_all();
        drop((queue, waker));
    }
}

impl Drop for OutboundRx {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) struct Listener(Arc<Mutex<Vec<Event>>>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        self.0.lock().push(event);
    }
}

pub(crate) enum Action {
    Send(Vec<u8>),
    Emit(TermEvent),
    Wake(u64),
}

pub(crate) struct Inner {
    pub(crate) term: Term<Listener>,
    parser: Processor,
    pending: Arc<Mutex<Vec<Event>>>,
    size: TermSize,
    palette: Palette,
    pub(crate) search: Option<Search>,
    pub(crate) url: Option<RegexSearch>,
    pub(crate) mouse: Mouse,
    pub(crate) replaying: bool,
    next_shell: Option<Box<dyn FnOnce() -> String + Send>>,
    shell_ended: bool,
    pub(crate) last_publish: Instant,
    publish_pending: bool,
    published: Option<u64>,
    spare: Option<Frame>,
    #[cfg(feature = "corpus")]
    publish_timings: Vec<Duration>,
}

impl Inner {
    pub(crate) fn actions(&mut self) -> Vec<Action> {
        let events = std::mem::take(&mut *self.pending.lock());
        let mut actions: Vec<Action> = events.into_iter().filter_map(|event| self.action(event)).collect();
        if let Some(generation) = self.published.take() {
            actions.push(Action::Wake(generation));
        }
        actions
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        let publish = self.publish_pending.then(|| self.last_publish + PUBLISH_INTERVAL);
        publish.into_iter().chain(self.parser.sync_timeout().sync_timeout()).min()
    }

    fn action(&self, event: Event) -> Option<Action> {
        match event {
            Event::PtyWrite(_) | Event::ColorRequest(..) | Event::TextAreaSizeRequest(_) | Event::Bell | Event::Notify { .. } | Event::ClipboardStore(..)
                if self.replaying =>
            {
                None
            }
            Event::PtyWrite(text) => Some(Action::Send(text.into_bytes())),
            Event::ColorRequest(index, format) => {
                let color = match self.term.colors()[index] {
                    Some(color) => color,
                    None if index == NamedColor::Cursor as usize => return None,
                    None => self.palette.color(index),
                };
                Some(Action::Send(format(color).into_bytes()))
            }
            Event::TextAreaSizeRequest(format) => {
                let pixels = |cells: u16, cell: u16| u16::try_from(u32::from(cells) * u32::from(cell)).unwrap_or(u16::MAX);
                let size = WindowSize {
                    num_lines: 1,
                    num_cols: 1,
                    cell_height: pixels(self.size.rows, self.size.cell_height),
                    cell_width: pixels(self.size.cols, self.size.cell_width),
                };
                Some(Action::Send(format(size).into_bytes()))
            }
            Event::ClipboardStore(ClipboardType::Clipboard, text) => Some(Action::Emit(TermEvent::ClipboardStore(text))),
            Event::Title(title) => Some(Action::Emit(TermEvent::Title(title))),
            Event::ResetTitle => Some(Action::Emit(TermEvent::ResetTitle)),
            Event::Bell => Some(Action::Emit(TermEvent::Bell)),
            Event::Notify { title, body } => Some(Action::Emit(TermEvent::Notify { title, body })),
            Event::CommandStart => Some(Action::Emit(TermEvent::CommandStart)),
            Event::CommandEnd(exit) => Some(Action::Emit(TermEvent::CommandEnd(exit))),
            Event::WorkingDirectory(url) => Some(Action::Emit(TermEvent::WorkingDirectory(url))),
            _ => None,
        }
    }
}

#[derive(Default)]
struct FlushState {
    deadline: Option<Instant>,
    stop: bool,
}

#[derive(Default)]
struct Flush {
    state: Mutex<FlushState>,
    changed: Condvar,
}

impl Flush {
    fn arm(&self, deadline: Option<Instant>) {
        let mut state = self.state.lock();
        if state.deadline != deadline {
            state.deadline = deadline;
            self.changed.notify_one();
        }
    }

    fn stop(&self) {
        self.state.lock().stop = true;
        self.changed.notify_one();
    }

    fn run(&self, terminal: &Weak<Terminal>) {
        let mut state = self.state.lock();
        while !state.stop {
            match state.deadline {
                None => self.changed.wait(&mut state),
                Some(deadline) => {
                    if self.changed.wait_until(&mut state, deadline).timed_out() && state.deadline == Some(deadline) {
                        state.deadline = None;
                        MutexGuard::unlocked(&mut state, || {
                            if let Some(terminal) = terminal.upgrade() {
                                terminal.flush_due();
                            }
                        });
                    }
                }
            }
        }
    }
}

pub struct Terminal {
    pub(crate) inner: FairMutex<Inner>,
    outbound: OutboundTx,
    events: Box<dyn Fn(TermEvent) + Send + Sync>,
    closed: AtomicBool,
    flush: Arc<Flush>,
    frame: Mutex<Option<Arc<Frame>>>,
    acquired: AtomicU64,
    notified: AtomicU64,
    fed: AtomicU64,
    pub(crate) typed: AtomicU64,
    frame_waker: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    closing: ReentrantMutex<()>,
}

impl Terminal {
    pub fn new(size: TermSize, palette: Palette, scrollback: usize, outbound: OutboundTx, events: Box<dyn Fn(TermEvent) + Send + Sync>) -> Arc<Terminal> {
        let size = size.clamped();
        let pending = Arc::default();
        let config = Config {
            kitty_keyboard: true,
            scrolling_history: scrollback,
            ..Default::default()
        };
        let term = Term::new(config, &size, Listener(Arc::clone(&pending)));
        let frame = Arc::new(Frame::new(&term, &palette, &[], None, None));
        let inner = Inner {
            term,
            parser: Processor::new(),
            pending,
            size,
            palette,
            search: None,
            url: None,
            mouse: Mouse::default(),
            replaying: false,
            next_shell: None,
            shell_ended: false,
            last_publish: Instant::now(),
            publish_pending: false,
            published: None,
            spare: None,
            #[cfg(feature = "corpus")]
            publish_timings: Vec::new(),
        };
        let flush = Arc::new(Flush::default());
        let terminal = Arc::new(Terminal {
            inner: FairMutex::new(inner),
            outbound,
            events,
            closed: AtomicBool::new(false),
            flush: flush.clone(),
            frame: Mutex::new(Some(frame)),
            acquired: AtomicU64::new(0),
            notified: AtomicU64::new(0),
            fed: AtomicU64::new(0),
            typed: AtomicU64::new(0),
            frame_waker: Mutex::new(None),
            closing: ReentrantMutex::new(()),
        });
        let weak = Arc::downgrade(&terminal);
        if spawn_named("rokan-term-sync", move || flush.run(&weak)).is_err() {
            terminal.close();
        }
        terminal
    }

    pub fn size(&self) -> TermSize {
        self.inner.lock().size
    }

    pub fn feed(&self, bytes: &[u8]) {
        self.fed.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        let actions = {
            let mut inner = self.inner.lock();
            if self.is_closed() {
                return;
            }
            if let Some(search) = &mut inner.search {
                search.rows = None;
            }
            let Inner {
                term,
                parser,
                next_shell,
                shell_ended,
                mouse,
                ..
            } = &mut *inner;
            if *shell_ended && let Some(note) = next_shell.take() {
                *parser = Processor::new();
                *mouse = Mouse::default();
                term.restart();
                parser.advance(term, COLOR_RESET);
                parser.advance(term, format!("\x1b[2m{}\x1b[m\r\n", note()).as_bytes());
            }
            parser.advance(term, bytes);
            if inner.last_publish.elapsed() < PUBLISH_INTERVAL {
                inner.publish_pending = true;
            } else {
                self.publish(&mut inner);
            }
            self.flush.arm(inner.deadline());
            inner.actions()
        };
        self.dispatch(actions);
    }

    pub fn next_shell(&self, note: impl FnOnce() -> String + Send + 'static) {
        let mut inner = self.inner.lock();
        inner.next_shell.get_or_insert_with(|| Box::new(note));
        inner.shell_ended = false;
    }

    pub fn fed_bytes(&self) -> u64 {
        self.fed.load(Ordering::Relaxed)
    }

    pub fn resize(&self, size: TermSize) {
        let size = size.clamped();
        let (staged, actions) = {
            let mut inner = self.inner.lock();
            if self.is_closed() {
                return;
            }
            if !inner.replaying {
                inner.term.resize(size);
            }
            inner.size = size;
            if let Some(search) = &mut inner.search {
                search.rows = None;
                search.focus = None;
            }
            self.publish(&mut inner);
            (self.outbound.stage(Outbound::Resize(size)), inner.actions())
        };
        if let Ok(wake) = staged {
            wake.run();
        }
        self.dispatch(actions);
    }

    pub fn replay(&self, step: Replay) {
        let actions = {
            let mut inner = self.inner.lock();
            if self.is_closed() || !inner.replaying && !matches!(step, Replay::Begin { .. }) {
                return;
            }
            inner.replaying = true;
            let window = inner.size;
            let fit = |cols: u16, rows: u16| ((1..=1024).contains(&cols) && (1..=1024).contains(&rows)).then(|| TermSize { cols, rows, ..window }.clamped());
            let mut actions = Vec::new();
            if let Some(search) = &mut inner.search {
                search.rows = None;
            }
            let Inner { term, parser, .. } = &mut *inner;
            let grid = match step {
                Replay::Begin { cols, rows } => {
                    *parser = Processor::new();
                    parser.advance(term, REPLAY_RESET);
                    inner.next_shell = None;
                    inner.mouse = Mouse::default();
                    if let Some(search) = &mut inner.search {
                        search.focus = None;
                    }
                    actions.extend([Action::Emit(TermEvent::Replay(true)), Action::Emit(TermEvent::ResetTitle)]);
                    fit(cols, rows)
                }
                Replay::Resize { cols, rows } => {
                    parser.stop_sync(term);
                    fit(cols, rows)
                }
                Replay::End => {
                    parser.stop_sync(term);
                    actions = inner.actions();
                    actions.push(Action::Emit(TermEvent::Replay(false)));
                    inner.replaying = false;
                    Some(window)
                }
            };
            if let Some(grid) = grid {
                inner.term.resize(grid);
            }
            self.publish(&mut inner);
            self.flush.arm(inner.deadline());
            actions.extend(inner.actions());
            actions
        };
        self.dispatch(actions);
    }

    pub fn set_palette(&self, palette: Palette) {
        let actions = {
            let mut inner = self.inner.lock();
            inner.palette = palette;
            self.publish(&mut inner);
            inner.actions()
        };
        self.dispatch(actions);
    }

    pub fn acquire(&self) -> Option<Arc<Frame>> {
        let slot = self.frame.lock();
        let frame = slot.clone()?;
        self.acquired.fetch_max(frame.header().generation, Ordering::SeqCst);
        Some(frame)
    }

    pub fn set_frame_waker(&self, waker: Option<Box<dyn Fn() + Send + Sync>>) {
        let old = {
            let mut slot = self.frame_waker.lock();
            std::mem::replace(&mut *slot, waker.filter(|_| !self.is_closed()))
        };
        drop(old);
    }

    #[cfg(feature = "corpus")]
    pub fn take_publish_timings(&self) -> Vec<Duration> {
        std::mem::take(&mut self.inner.lock().publish_timings)
    }

    #[cfg(feature = "corpus")]
    pub fn flush_pending(&self) {
        let actions = {
            let mut inner = self.inner.lock();
            if self.is_closed() || !inner.publish_pending {
                return;
            }
            self.publish(&mut inner);
            self.flush.arm(inner.deadline());
            inner.actions()
        };
        self.dispatch(actions);
    }

    pub fn close(&self) {
        let _closing = self.closing.lock();
        let frame = {
            let _callback = self.frame_waker.lock();
            let mut slot = self.frame.lock();
            self.closed.store(true, Ordering::SeqCst);
            slot.take()
        };
        drop(frame);
        self.outbound.close();
        self.flush.stop();
        let waker = {
            let mut slot = self.frame_waker.lock();
            if let Some(waker) = &*slot {
                waker();
            }
            slot.take()
        };
        drop(waker);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn shows(&self, inner: &Inner, generation: u64) -> bool {
        !inner.replaying && !inner.publish_pending && self.frame.lock().as_ref().is_some_and(|frame| frame.header().generation == generation)
    }

    pub(crate) fn send(&self, msg: Outbound) -> Result<(), SendError> {
        self.outbound.send(msg)
    }

    pub(crate) fn publish(&self, inner: &mut Inner) {
        #[cfg(feature = "corpus")]
        let start = Instant::now();
        inner.publish_pending = false;
        if inner.replaying {
            return;
        }
        inner.last_publish = Instant::now();
        let (matches, focused) = inner.search.as_mut().map(|search| search.highlights(&inner.term)).unwrap_or_default();
        let previous = self.frame.lock().clone();
        if let Some(frame) = previous.and_then(|previous| previous.next(&inner.term, &inner.palette, &matches, focused.as_ref(), &mut inner.spare)) {
            let generation = frame.header().generation;
            let frame = Arc::new(frame);
            let replaced = {
                let mut slot = self.frame.lock();
                if slot.is_some() {
                    inner.published = Some(generation);
                }
                slot.as_mut().map(|current| std::mem::replace(current, frame))
            };
            inner.spare = replaced.and_then(|replaced| Arc::try_unwrap(replaced).ok());
        }
        #[cfg(feature = "corpus")]
        inner.publish_timings.push(start.elapsed());
    }

    fn flush_due(&self) {
        let actions = {
            let mut inner = self.inner.lock();
            if self.is_closed() {
                return;
            }
            let now = Instant::now();
            let sync_due = inner.parser.sync_timeout().sync_timeout().is_some_and(|deadline| deadline <= now);
            if sync_due {
                if let Some(search) = &mut inner.search {
                    search.rows = None;
                }
                let Inner { term, parser, .. } = &mut *inner;
                parser.stop_sync(term);
            }
            if sync_due || inner.publish_pending && inner.last_publish + PUBLISH_INTERVAL <= now {
                self.publish(&mut inner);
            }
            self.flush.arm(inner.deadline());
            inner.actions()
        };
        self.dispatch(actions);
    }

    pub fn reset_parser(&self) {
        self.end_output(true);
    }

    #[cfg(feature = "local-pty")]
    pub(crate) fn finish_output(&self) {
        self.end_output(false);
    }

    fn end_output(&self, reset_parser: bool) {
        let actions = {
            let mut inner = self.inner.lock();
            if self.is_closed() {
                return;
            }
            if let Some(search) = &mut inner.search {
                search.rows = None;
            }
            let Inner { term, parser, .. } = &mut *inner;
            parser.stop_sync(term);
            if reset_parser {
                *parser = Processor::new();
                inner.shell_ended = true;
            }
            self.publish(&mut inner);
            self.flush.arm(inner.deadline());
            inner.actions()
        };
        self.dispatch(actions);
    }

    pub(crate) fn dispatch(&self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Send(bytes) => {
                    let _ = self.send(Outbound::Bytes(bytes));
                }
                Action::Emit(event) => (self.events)(event),
                Action::Wake(generation) => {
                    let claimed = self.notified.try_update(Ordering::SeqCst, Ordering::SeqCst, |notified| {
                        let acquired = self.acquired.load(Ordering::SeqCst);
                        (generation > acquired && notified <= acquired).then_some(generation)
                    });
                    if claimed.is_ok() {
                        (self.events)(TermEvent::Wakeup);
                        if let Some(waker) = &*self.frame_waker.lock()
                            && !self.is_closed()
                        {
                            waker();
                        }
                    }
                }
            }
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.flush.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex, OnceLock, Weak};
    use std::thread;
    use std::time::Duration;

    use super::*;
    use crate::index::{Column, Line};
    use crate::term::cell::Flags;

    const SIZE: TermSize = TermSize {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };

    #[test]
    fn grid_floors_after_rounding_cell_pixels() {
        let fit = |cols, rows| TermSize::fit(8.0 * cols + 2.0 * 4.0, 16.0 * rows + 2.0 * 4.0, 4.0, 1.0, 8.0, 16.0);
        assert_eq!(fit(10.99, 5.99), Some(TermSize { cols: 10, rows: 5, ..SIZE }));
        assert_eq!(fit(100.0, 30.0), Some(TermSize { cols: 100, rows: 30, ..SIZE }));
        assert_eq!(TermSize::fit(320.0, 192.0, 0.0, 2.0, 3.75, 8.24), Some(SIZE));
    }

    #[test]
    fn invalid_grid_inputs_skip_resize() {
        for invalid in [0.0, -1.0, f64::NAN] {
            assert_eq!(TermSize::fit(invalid, 100.0, 0.0, 1.0, 8.0, 16.0), None);
            assert_eq!(TermSize::fit(100.0, invalid, 0.0, 1.0, 8.0, 16.0), None);
            assert_eq!(TermSize::fit(100.0, 100.0, 0.0, invalid, 8.0, 16.0), None);
        }
        for invalid in [0.4, 0.0, -1.0, f64::NAN] {
            assert_eq!(TermSize::fit(100.0, 100.0, 0.0, 1.0, invalid, 16.0), None);
            assert_eq!(TermSize::fit(100.0, 100.0, 0.0, 1.0, 8.0, invalid), None);
        }
        assert_eq!(TermSize::fit(100.0, 100.0, f64::NAN, 1.0, 8.0, 16.0), None);
    }

    #[test]
    fn empty_bounds_skip_resize_and_nonempty_bounds_clamp() {
        let fit = |w, h| TermSize::fit(w, h, 4.0, 1.0, 8.0, 16.0);
        for (w, h) in [(0.0, 1.0), (1.0, 0.0), (0.0, 0.0), (-1.0, 1.0)] {
            assert_eq!(fit(w, h), None);
        }
        assert_eq!(fit(1.0, 1.0), Some(TermSize { cols: 2, rows: 1, ..SIZE }));
        assert_eq!(
            fit(2e6, 2e6),
            Some(TermSize {
                cols: u16::MAX,
                rows: u16::MAX,
                ..SIZE
            })
        );
        assert_eq!(
            TermSize::fit(300000.0, 300000.0, 0.0, 1.0, 100000.0, 100000.0),
            Some(TermSize {
                cols: 3,
                rows: 3,
                cell_width: u16::MAX,
                cell_height: u16::MAX
            })
        );
    }

    fn setup(capacity: usize) -> (Arc<Terminal>, OutboundRx, Arc<Mutex<Vec<TermEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let (tx, rx) = outbound_channel(capacity);
        let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(move |event| sink.lock().unwrap().push(event)));
        (terminal, rx, events)
    }

    fn emitted(events: &Mutex<Vec<TermEvent>>) -> Vec<TermEvent> {
        events.lock().unwrap().iter().filter(|event| **event != TermEvent::Wakeup).cloned().collect()
    }

    fn cell(terminal: &Terminal, line: i32, column: usize) -> char {
        terminal.inner.lock().term.grid()[Line(line)][Column(column)].c
    }

    fn drain(rx: &OutboundRx) -> Vec<Outbound> {
        let mut out = Vec::new();
        while let TryRecv::Msg(msg) = rx.try_recv() {
            out.push(msg);
        }
        out
    }

    fn reply(terminal: &Terminal, rx: &OutboundRx, input: &[u8]) -> Vec<Outbound> {
        terminal.feed(input);
        drain(rx)
    }

    #[test]
    fn fed_bytes_counts_input() {
        let (terminal, _rx, _events) = setup(16);
        terminal.feed(b"hello");
        terminal.feed(b"world");
        assert_eq!(terminal.fed_bytes(), 10);
        terminal.resize(TermSize { cols: 100, ..SIZE });
        assert_eq!(terminal.fed_bytes(), 10);
    }

    #[test]
    fn session_split_utf8_across_feeds() {
        let (terminal, _rx, _events) = setup(16);
        terminal.feed(b"\xe4\xb8");
        terminal.feed(b"\xad");
        assert_eq!(cell(&terminal, 0, 0), '中');
    }

    #[test]
    fn session_invalid_utf8_is_replacement() {
        let (terminal, _rx, _events) = setup(16);
        terminal.feed(b"a\xffb");
        assert_eq!([cell(&terminal, 0, 0), cell(&terminal, 0, 1), cell(&terminal, 0, 2)], ['a', '\u{fffd}', 'b']);
    }

    #[test]
    fn session_parser_replies_go_outbound() {
        let (terminal, rx, events) = setup(16);
        assert_eq!(reply(&terminal, &rx, b"\x1b[c"), [Outbound::Bytes(b"\x1b[?6c".to_vec())]);
        assert_eq!(reply(&terminal, &rx, b"\x1b[>c"), [Outbound::Bytes(b"\x1b[>0;2600;1c".to_vec())]);
        assert_eq!(reply(&terminal, &rx, b"\x1b[5n"), [Outbound::Bytes(b"\x1b[0n".to_vec())]);
        assert_eq!(reply(&terminal, &rx, b"\x1b[3;5H\x1b[6n"), [Outbound::Bytes(b"\x1b[3;5R".to_vec())]);
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn session_color_query_uses_override() {
        let (terminal, rx, _events) = setup(16);
        assert_eq!(
            reply(&terminal, &rx, b"\x1b]10;?\x07"),
            [Outbound::Bytes(b"\x1b]10;rgb:d8d8/d8d8/d8d8\x07".to_vec())]
        );
        terminal.feed(b"\x1b]10;rgb:12/34/56\x07");
        assert_eq!(
            reply(&terminal, &rx, b"\x1b]10;?\x07"),
            [Outbound::Bytes(b"\x1b]10;rgb:1212/3434/5656\x07".to_vec())]
        );
    }

    #[test]
    fn session_cursor_color_query_needs_override() {
        let (terminal, rx, _events) = setup(16);
        assert!(reply(&terminal, &rx, b"\x1b]12;?\x07").is_empty());
        terminal.feed(b"\x1b]12;rgb:12/34/56\x07");
        assert_eq!(
            reply(&terminal, &rx, b"\x1b]12;?\x07"),
            [Outbound::Bytes(b"\x1b]12;rgb:1212/3434/5656\x07".to_vec())]
        );
    }

    #[test]
    fn session_text_area_pixels_saturate() {
        let (terminal, rx, _events) = setup(16);
        assert_eq!(reply(&terminal, &rx, b"\x1b[14t"), [Outbound::Bytes(b"\x1b[4;384;640t".to_vec())]);
        terminal.resize(TermSize {
            cols: 1000,
            rows: 1000,
            cell_width: 100,
            cell_height: 100,
        });
        drain(&rx);
        assert_eq!(reply(&terminal, &rx, b"\x1b[14t"), [Outbound::Bytes(b"\x1b[4;65535;65535t".to_vec())]);
    }

    #[test]
    fn session_osc52_store_is_event_load_is_dropped() {
        let (terminal, rx, events) = setup(16);
        terminal.feed(b"\x1b]52;c;aGVsbG8=\x07");
        assert_eq!(*events.lock().unwrap(), [TermEvent::ClipboardStore("hello".into())]);
        events.lock().unwrap().clear();
        assert!(reply(&terminal, &rx, b"\x1b]52;c;?\x07").is_empty());
        terminal.feed(b"\x1b]52;p;aGVsbG8=\x07");
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn session_title_and_bell() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b]0;hi\x07");
        terminal.feed(b"\x07");
        assert_eq!(*events.lock().unwrap(), [TermEvent::Title("hi".into()), TermEvent::Bell]);
    }

    #[test]
    fn session_osc9_and_777_are_notify_events() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b]9;build done\x07");
        terminal.feed(b"\x1b]777;notify;CI;passed\x1b\\");
        terminal.feed(b"\x1b]777;notify;CI\x07");
        assert_eq!(
            *events.lock().unwrap(),
            [
                TermEvent::Notify {
                    title: None,
                    body: "build done".into()
                },
                TermEvent::Notify {
                    title: Some("CI".into()),
                    body: "passed".into()
                },
                TermEvent::Notify {
                    title: Some("CI".into()),
                    body: String::new()
                },
            ]
        );
    }

    #[test]
    fn session_notify_text_survives_semicolons_bad_utf8_and_split_feeds() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b]9;a; b;c\x07");
        terminal.feed(b"\x1b]777;notify;t;x;y\x07");
        terminal.feed(b"\x1b]9;a\xffb\x07");
        terminal.feed(b"\x1b]9;hel");
        terminal.feed(b"lo\x07");
        assert_eq!(
            *events.lock().unwrap(),
            [
                TermEvent::Notify {
                    title: None,
                    body: "a; b;c".into()
                },
                TermEvent::Notify {
                    title: Some("t".into()),
                    body: "x;y".into()
                },
                TermEvent::Notify {
                    title: None,
                    body: "a\u{fffd}b".into()
                },
                TermEvent::Notify {
                    title: None,
                    body: "hello".into()
                },
            ]
        );
    }

    #[test]
    fn session_notify_payload_is_capped() {
        let (terminal, _rx, events) = setup(16);
        let mut osc = b"\x1b]9;".to_vec();
        osc.extend(std::iter::repeat_n(b'x', 300_000));
        osc.push(0x07);
        terminal.feed(&osc);
        let events = events.lock().unwrap();
        assert!(matches!(&events[..], [TermEvent::Notify { title: None, body }] if body.len() == 1024));
    }

    #[test]
    fn session_conemu_osc9_and_other_777_are_not_notifications() {
        let (terminal, _rx, events) = setup(16);
        for seq in [
            &b"\x1b]9;4;1;50\x07"[..],
            b"\x1b]9;9;/tmp\x07",
            b"\x1b]9;12\x07",
            b"\x1b]9;1;500\x07",
            b"\x1b]9;\x07",
            b"\x1b]9\x07",
            b"\x1b]777;precmd\x07",
            b"\x1b]777;notify\x07",
        ] {
            terminal.feed(seq);
        }
        assert!(events.lock().unwrap().is_empty());
        terminal.feed(b"\x1b]9;13 files changed\x07");
        terminal.feed(b"\x1b]9;13\x07");
        assert_eq!(events.lock().unwrap().len(), 2);
    }

    #[test]
    fn session_osc133_reports_command_start_and_end() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;0\x07");
        terminal.feed(b"\x1b]133;C;cmdline=ls\x1b\\\x1b]133;D;127;aid=7\x1b\\");
        terminal.feed(b"\x1b]133;D\x07\x1b]133;D;err\x07\x1b]133;Cx\x07");
        assert_eq!(
            *events.lock().unwrap(),
            [
                TermEvent::CommandStart,
                TermEvent::CommandEnd(Some(0)),
                TermEvent::CommandStart,
                TermEvent::CommandEnd(Some(127)),
                TermEvent::CommandEnd(None),
                TermEvent::CommandEnd(None),
            ]
        );
    }

    #[test]
    fn session_osc7_reports_the_working_directory() {
        let (terminal, _rx, events) = setup(16);
        let osc = |payload: &[u8]| [b"\x1b]7;", payload, b"\x07"].concat();
        terminal.feed(&osc(b"file://host/home/a"));
        terminal.feed(b"\x1b]7;file://h/b\x1b\\");
        terminal.feed(&osc(b"file://h/a;b"));
        terminal.feed(&osc(b"file://h/a\xffb"));
        terminal.feed(&osc(b""));
        terminal.feed(b"\x1b]7\x07");
        let exact = [b"file://h/".as_slice(), &[b'x'; 4096 - 9]].concat();
        terminal.feed(&osc(&exact));
        terminal.feed(&osc(&[exact.as_slice(), b"x"].concat()));
        terminal.feed(&osc(&[b'x'; 300_000]));
        assert_eq!(
            emitted(&events),
            [
                TermEvent::WorkingDirectory("file://host/home/a".into()),
                TermEvent::WorkingDirectory("file://h/b".into()),
                TermEvent::WorkingDirectory(String::from_utf8(exact).unwrap()),
            ]
        );
    }

    #[test]
    fn prompt_start_emits_nothing_and_marks_the_cursor_cell() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"ab\x1b]133;A;click_events=1\x07$ ");
        assert!(emitted(&events).is_empty());
        let flags = |column| terminal.inner.lock().term.grid()[Line(0)][Column(column)].flags;
        assert!(flags(2).contains(Flags::PROMPT));
        assert_eq!(cell(&terminal, 0, 2), '$');
        assert!(!flags(0).contains(Flags::PROMPT) && !flags(3).contains(Flags::PROMPT));
    }

    #[test]
    fn prompt_marks_stay_off_the_alternate_screen() {
        let (terminal, _rx, _events) = setup(16);
        terminal.feed(b"\x1b[?1049h\x1b]133;A\x07$ ");
        assert_eq!(cell(&terminal, 0, 0), '$');
        assert!(!terminal.inner.lock().term.grid()[Line(0)][Column(0)].flags.contains(Flags::PROMPT));
    }

    #[test]
    fn reset_parser_drops_an_unfinished_sequence() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b]9;old shell");
        terminal.reset_parser();
        terminal.feed(b"hi\x07");
        assert_eq!(emitted(&events), [TermEvent::Bell]);
        assert_eq!((cell(&terminal, 0, 0), cell(&terminal, 0, 1)), ('h', 'i'));
    }

    #[test]
    fn reset_parser_applies_a_pending_synchronized_update() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b[?2026hX\x07");
        terminal.reset_parser();
        assert_eq!(cell(&terminal, 0, 0), 'X');
        assert!(events.lock().unwrap().contains(&TermEvent::Bell));
    }

    #[test]
    fn session_callbacks_run_without_lock() {
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let slot: Arc<OnceLock<Weak<Terminal>>> = Arc::new(OnceLock::new());
            let inner = slot.clone();
            let (tx, _rx) = outbound_channel(16);
            let callback = move |_| {
                if let Some(terminal) = inner.get().and_then(Weak::upgrade) {
                    terminal.resize(TermSize { cols: 40, ..SIZE });
                }
            };
            let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(callback));
            slot.set(Arc::downgrade(&terminal)).unwrap();
            terminal.feed(b"\x07");
            done_tx.send(terminal.size().cols).unwrap();
        });
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(40));
    }

    #[test]
    fn session_resize_goes_outbound_even_when_full() {
        let (terminal, rx, _events) = setup(1);
        assert_eq!(terminal.send(Outbound::Bytes(b"a".to_vec())), Ok(()));
        assert_eq!(terminal.send(Outbound::Bytes(b"b".to_vec())), Err(SendError::Full));
        let size = TermSize { cols: 100, ..SIZE };
        terminal.resize(size);
        assert_eq!(rx.recv(), Some(Outbound::Resize(size)));
        assert_eq!(rx.recv(), Some(Outbound::Bytes(b"a".to_vec())));
    }

    #[test]
    fn session_flush_spawn_failure_closes_only_the_new_terminal() {
        let (existing, _rx, _) = setup(1);
        crate::thread::FAIL_NEXT.set(true);
        let (failed, rx, _) = setup(1);
        assert!(failed.is_closed());
        assert_eq!(rx.try_recv(), TryRecv::Closed);
        assert!(!existing.is_closed());
        assert!(!setup(1).0.is_closed());
    }

    #[cfg(feature = "corpus")]
    #[test]
    fn session_flush_pending_publishes_throttled_feed() {
        let (terminal, _rx, _events) = setup(16);
        terminal.inner.lock().last_publish = Instant::now() + Duration::from_secs(60);
        terminal.feed(b"x");
        assert!(terminal.take_publish_timings().is_empty());
        terminal.flush_pending();
        assert_eq!(terminal.take_publish_timings().len(), 1);
        assert_eq!(terminal.acquire().unwrap().cells()[0].ch, u32::from('x'));
        terminal.flush_pending();
        assert!(terminal.take_publish_timings().is_empty());
    }

    #[test]
    fn session_resize_never_regresses() {
        let (terminal, rx, _events) = setup(16);
        let a = TermSize { cols: 50, ..SIZE };
        let b = TermSize { cols: 60, ..SIZE };
        terminal.resize(a);
        terminal.resize(b);
        assert_eq!(drain(&rx), [Outbound::Resize(b)]);
        assert_eq!(rx.try_recv(), TryRecv::Empty);
    }

    #[test]
    fn session_waker_called() {
        let (terminal, rx, _events) = setup(16);
        let calls = Arc::new(Mutex::new(0));
        let counter = calls.clone();
        rx.set_waker(Box::new(move || *counter.lock().unwrap() += 1));
        terminal.feed(b"\x1b[5n");
        assert_eq!(*calls.lock().unwrap(), 1);
        assert!(matches!(rx.try_recv(), TryRecv::Msg(Outbound::Bytes(_))));
        assert_eq!(rx.try_recv(), TryRecv::Empty);
        terminal.resize(TermSize { cols: 70, ..SIZE });
        assert_eq!(*calls.lock().unwrap(), 2);
        assert!(matches!(rx.try_recv(), TryRecv::Msg(Outbound::Resize(_))));
        terminal.close();
        assert_eq!(*calls.lock().unwrap(), 3);
        assert_eq!(rx.try_recv(), TryRecv::Closed);
    }

    #[test]
    fn session_tiny_size_is_clamped() {
        let (terminal, _rx, _events) = setup(16);
        for (cols, rows) in [(0, 0), (1, 1)] {
            terminal.resize(TermSize { cols, rows, ..SIZE });
            let inner = terminal.inner.lock();
            assert_eq!((inner.term.grid().columns(), inner.term.grid().screen_lines()), (2, 1));
        }
        assert_eq!((terminal.size().cols, terminal.size().rows), (2, 1));
        terminal.feed("中🙂".as_bytes());
    }

    #[test]
    fn session_kitty_stack_overflow_does_not_panic() {
        let (terminal, _rx, _events) = setup(16);
        for _ in 0..4097 {
            terminal.feed(b"\x1b[>1u");
        }
    }

    #[test]
    fn session_sync_update_flushes_on_timeout() {
        let (terminal, _rx, _events) = setup(16);
        terminal.feed(b"\x1b[?2026hX");
        assert_eq!(cell(&terminal, 0, 0), ' ');
        let start = Instant::now();
        loop {
            let late = start.elapsed() >= Duration::from_secs(5);
            if cell(&terminal, 0, 0) == 'X' {
                break;
            }
            assert!(!late, "synchronized update never flushed");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn session_close_disconnects_and_ignores_input() {
        let (terminal, rx, events) = setup(16);
        terminal.close();
        assert!(terminal.is_closed());
        assert_eq!(rx.recv(), None);
        terminal.feed(b"x\x07");
        assert_eq!(cell(&terminal, 0, 0), ' ');
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn session_close_wakes_once_then_never() {
        let (terminal, _rx, _events) = setup(16);
        let calls = Arc::new(AtomicU64::new(0));
        let waker = |calls: &Arc<AtomicU64>| {
            let calls = calls.clone();
            Some(Box::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
            }) as Box<dyn Fn() + Send + Sync>)
        };
        terminal.set_frame_waker(waker(&calls));
        terminal.close();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        terminal.dispatch(vec![Action::Wake(u64::MAX)]);
        terminal.set_frame_waker(waker(&calls));
        terminal.dispatch(vec![Action::Wake(u64::MAX)]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn session_flusher_after_close_does_nothing() {
        let (terminal, _rx, events) = setup(16);
        terminal.feed(b"\x1b[?2026hX\x07");
        let guard = terminal.inner.lock();
        thread::sleep(Duration::from_millis(250));
        terminal.close();
        drop(guard);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(cell(&terminal, 0, 0), ' ');
        assert!(events.lock().unwrap().is_empty());
    }

    #[test]
    fn session_replacing_waker_drops_old_one_unlocked() {
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let (terminal, rx, _events) = setup(16);
            rx.set_waker(Box::new(move || {
                let _ = terminal.size();
            }));
            rx.set_waker(Box::new(|| {}));
            done_tx.send(rx.try_recv()).unwrap();
        });
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(TryRecv::Closed));
    }

    #[test]
    fn session_receiver_close_refuses_input_and_drops_waker() {
        let (terminal, rx, _events) = setup(16);
        let captured = Arc::new(());
        let held = captured.clone();
        rx.set_waker(Box::new(move || {
            let _ = &held;
        }));
        assert!(terminal.text("a"));
        rx.close();
        assert_eq!(Arc::strong_count(&captured), 1);
        assert_eq!(rx.try_recv(), TryRecv::Closed);
        assert!(!terminal.text("b"));
        terminal.resize(TermSize { cols: 70, ..SIZE });
        assert_eq!(rx.try_recv(), TryRecv::Closed);
        drop(rx);
        assert!(!terminal.text("c"));
        assert!(terminal.acquire().is_some());
    }

    #[test]
    fn session_receiver_close_wakes_blocked_recv() {
        let (_tx, rx) = outbound_channel(4);
        let rx = Arc::new(rx);
        let (done_tx, done_rx) = mpsc::channel();
        let blocked = rx.clone();
        thread::spawn(move || done_tx.send(blocked.recv()).unwrap());
        thread::sleep(Duration::from_millis(50));
        rx.close();
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)).unwrap(), None);
    }

    mod replay {
        use super::*;
        use crate::grid::Cursor;
        use crate::input::{Key, KeyEvent, KeyLocation, KeyState, Mods, MouseAction, MouseButton, MouseEvent};
        use crate::interact::{SelectionKind, Side};
        use crate::term::TermMode;
        use crate::term::cell::Cell;
        use crate::term::color::COUNT;
        use crate::vte::ansi::{CursorStyle, Rgb};

        fn grid(terminal: &Terminal) -> (usize, usize) {
            let inner = terminal.inner.lock();
            (inner.term.columns(), inner.term.screen_lines())
        }

        fn text(terminal: &Terminal, line: i32) -> String {
            let inner = terminal.inner.lock();
            inner.term.grid()[Line(line)]
                .into_iter()
                .map(|cell| cell.c)
                .collect::<String>()
                .trim_end()
                .to_owned()
        }

        fn generation(terminal: &Terminal) -> u64 {
            terminal.acquire().unwrap().header().generation
        }

        #[derive(Debug, PartialEq)]
        struct Snapshot {
            grid: (usize, usize, usize),
            cells: Vec<Cell>,
            cursor: Cursor<Cell>,
            saved: Cursor<Cell>,
            style: CursorStyle,
            mode: TermMode,
            colors: Vec<Option<Rgb>>,
            selected: bool,
            focused: bool,
        }

        fn snapshot(terminal: &Terminal) -> Snapshot {
            let inner = terminal.inner.lock();
            let term = &inner.term;
            let cells = (term.topmost_line().0..=term.bottommost_line().0)
                .flat_map(|line| term.grid()[Line(line)].into_iter().cloned().collect::<Vec<_>>())
                .collect();
            Snapshot {
                grid: (term.columns(), term.screen_lines(), term.grid().history_size()),
                cells,
                cursor: term.grid().cursor.clone(),
                saved: term.grid().saved_cursor.clone(),
                style: term.cursor_style(),
                mode: *term.mode(),
                colors: (0..COUNT).map(|index| term.colors()[index]).collect(),
                selected: term.selection.is_some(),
                focused: inner.search.as_ref().is_some_and(|search| search.focus.is_some()),
            }
        }

        const RECORDED: &[u8] = b"\x1b]7;file://h/srv\x07\x1b]133;A\x07$ \x1b[1;31mred\x1b[m\r\n\
            a line that is longer than forty columns so that it wraps once\r\n\x1b]4;3;rgb:10/20/30\x07\x1b[?2004h\x1b[5;7Hend\x1b[?1049h\x1b[2;2Halt";

        #[test]
        fn another_shell_starts_below_the_old_text_without_the_old_modes() {
            let (terminal, _rx, _events) = setup(16);
            terminal.feed(b"$ vim a\r\nabove\x1b[A\x1b[>1u\x1b[4;9r\x1b[2;1H\x1b[?1049h\x1b[?1;25l\x1b[?1000;1006;2004h\x1b=\x1b[31mtext\x1b[");
            terminal.next_shell(|| "-- first --".to_owned());
            terminal.next_shell(|| "-- second --".to_owned());
            terminal.feed(b"m late");
            assert_eq!(text(&terminal, 1), "text late", "the old shell still writes until the next one starts");
            terminal.reset_parser();
            terminal.feed(b"Welcome");
            let lines: Vec<String> = (0..5).map(|line| text(&terminal, line)).collect();
            assert_eq!(lines, ["$ vim a", "above", "-- first --", "Welcome", ""]);
            {
                let inner = terminal.inner.lock();
                assert_eq!(*inner.term.mode(), TermMode::default());
                let flags = |line| inner.term.grid()[Line(line)][Column(0)].flags;
                assert!(flags(2).contains(Flags::DIM) && !flags(3).contains(Flags::DIM));
            }
            terminal.feed(&b"\r\nline".repeat(30));
            assert_eq!(
                (text(&terminal, 0), text(&terminal, 23)),
                ("line".to_owned(), "line".to_owned()),
                "the old scroll region is gone"
            );
        }

        #[test]
        fn the_note_of_another_shell_needs_no_output_and_starts_a_line() {
            let (terminal, _rx, _events) = setup(16);
            for before in ["", "$ "] {
                terminal.feed(b"\x1b[H\x1b[2J");
                terminal.feed(before.as_bytes());
                terminal.next_shell(|| "note".to_owned());
                terminal.reset_parser();
                terminal.feed(b"");
                let line = i32::from(!before.is_empty());
                assert_eq!(
                    (text(&terminal, line), text(&terminal, line + 1)),
                    ("note".to_owned(), String::new()),
                    "{before:?}"
                );
            }
        }

        #[test]
        fn a_replay_drops_the_note_of_another_shell() {
            let (terminal, _rx, _events) = setup(16);
            terminal.next_shell(|| "note".to_owned());
            terminal.reset_parser();
            terminal.replay(Replay::Begin { cols: 80, rows: 24 });
            terminal.feed(b"$ kept");
            terminal.replay(Replay::End);
            terminal.feed(b"");
            assert_eq!((text(&terminal, 0), text(&terminal, 1)), ("$ kept".to_owned(), String::new()));
        }

        #[test]
        fn a_replay_is_laid_out_at_its_recorded_size_and_ends_at_the_real_one() {
            let (terminal, _rx, _events) = setup(16);
            let line = "x".repeat(60);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(line.as_bytes());
            assert_eq!(grid(&terminal), (40, 10));
            assert_eq!((text(&terminal, 0).len(), text(&terminal, 1).len()), (40, 20));
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
            assert_eq!(text(&terminal, 0), line);
            assert_eq!(text(&terminal, 1), "");
        }

        #[test]
        fn a_resize_step_changes_the_layout_mid_replay() {
            let (terminal, _rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b[1;30HA");
            terminal.replay(Replay::Resize { cols: 20, rows: 5 });
            assert_eq!(grid(&terminal), (20, 5));
            terminal.feed(b"\x1b[5;30HB");
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
            assert_eq!(cell(&terminal, 0, 29), 'A');
            assert_eq!(cell(&terminal, 4, 19), 'B');
        }

        #[test]
        fn a_begin_inside_a_replay_starts_over() {
            let (terminal, _rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"old\r\n".repeat(20).as_slice());
            terminal.feed(b"\x1b[?1049h\x1b[?1000hold\x1b]0;ti");
            terminal.replay(Replay::Begin { cols: 30, rows: 5 });
            assert_eq!(grid(&terminal), (30, 5));
            terminal.feed(b"new\x07");
            terminal.replay(Replay::End);
            assert_eq!(text(&terminal, 0), "new");
            let inner = terminal.inner.lock();
            assert_eq!(inner.term.grid().history_size(), 0);
            assert!(!inner.term.mode().intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE));
        }

        #[test]
        fn a_replay_into_a_used_terminal_equals_one_into_a_fresh_terminal() {
            let (fresh, fresh_rx, fresh_events) = setup(16);
            let (used, used_rx, used_events) = setup(16);
            for line in 0..40 {
                used.feed(format!("\x1b]133;A\x07$ zzz {line}\r\n").as_bytes());
            }
            used.feed(b"\x1b]4;1;rgb:01/02/03\x07\x1b]10;rgb:04/05/06\x07\x1b]11;rgb:07/08/09\x07\x1b]12;rgb:0a/0b/0c\x07");
            used.feed(b"\x1b]0;stacked\x07\x1b[22;0t\x1b]0;used\x07\x1b]7;file://h/used\x07");
            used.feed(b"\x1b[?1h\x1b[?2004h\x1b[>1u\x1b[?1000h\x1b[?1006h\x1b[5 q\x1b[3g\x1b[1;5H\x1bH");
            used.feed(b"\x1b[?1049h\x1b[>3ualt screen\x1b[3;3H\x1b7\x1b[?1049l");
            used.feed(b"\x1b[6;6H\x1b7\x1b(0\x1b)0\x1b*0\x1b+0\x0e\x1b[1;32m\x1b]8;;http://x/\x07");
            let press = MouseEvent {
                button: MouseButton::Left,
                action: MouseAction::Press,
                col: 1,
                row: 1,
                mods: Mods::empty(),
            };
            assert!(used.mouse(&press));
            used.search("zzz").unwrap();
            assert!(used.search_next(true));
            used.scroll_display(5);
            used.select_start(SelectionKind::Simple, 0, 0, Side::Left);
            used.select_update(3, 0, Side::Right);
            used.feed(b"\x1b[?2026hheld\x1b]0;stale\x07\x1b]0;half");
            let used_snapshot = snapshot(&used);
            assert!(used_snapshot.selected && used_snapshot.focused);
            assert_ne!(used.inner.lock().term.grid().display_offset(), 0);
            assert!(used_snapshot != snapshot(&fresh));
            drain(&used_rx);
            used_events.lock().unwrap().clear();
            for terminal in [&fresh, &used] {
                terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            }
            let begun = snapshot(&used);
            assert!(!begun.selected && !begun.focused);
            assert_eq!(used.inner.lock().term.grid().display_offset(), 0);
            for terminal in [&fresh, &used] {
                terminal.feed(RECORDED);
                terminal.replay(Replay::End);
            }
            let same = |stage: &str| {
                assert!(snapshot(&used) == snapshot(&fresh), "{stage}: snapshots differ");
                assert_eq!(emitted(&used_events), emitted(&fresh_events), "{stage}");
                assert_eq!(drain(&used_rx), drain(&fresh_rx), "{stage}");
                fresh_events.lock().unwrap().clear();
                used_events.lock().unwrap().clear();
            };
            same("replay");
            let release = MouseEvent {
                action: MouseAction::Release,
                mods: Mods::SHIFT,
                ..press
            };
            for terminal in [&fresh, &used] {
                terminal.feed(b"\x1b[23;0t\x1b[22;0t\x1b[23;0t\x1b[?u\x1b[?1000h\x1b[?1006h");
                terminal.mouse(&release);
            }
            same("title stack, alternate keyboard modes and mouse");
            for terminal in [&fresh, &used] {
                terminal.feed(b"\x1b[?1049l\x1b[?u");
            }
            same("primary screen, its saved cursor and keyboard modes");
            for terminal in [&fresh, &used] {
                terminal.feed(b"\x1b[H\tA\tB\tC\x1b)0q\x1b8D");
            }
            same("tab stops, active charset and restored cursor");
        }

        #[test]
        fn nothing_is_sent_to_the_server_by_a_replays_sizes() {
            let (terminal, rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            assert_eq!(grid(&terminal), (40, 10));
            terminal.replay(Replay::Resize { cols: 30, rows: 8 });
            assert_eq!(grid(&terminal), (30, 8));
            terminal.replay(Replay::Begin { cols: 50, rows: 12 });
            assert_eq!(grid(&terminal), (50, 12));
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
            assert!(drain(&rx).is_empty());
        }

        #[test]
        fn a_window_resize_during_a_replay_is_reported_and_applied_at_the_end() {
            let (terminal, rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            let window = TermSize { cols: 100, rows: 30, ..SIZE };
            terminal.resize(window);
            assert_eq!(drain(&rx), [Outbound::Resize(window)]);
            assert_eq!(grid(&terminal), (40, 10));
            terminal.feed(b"x".repeat(50).as_slice());
            assert_eq!(text(&terminal, 1), "x".repeat(10));
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (100, 30));
            assert_eq!(text(&terminal, 0), "x".repeat(50));
            assert!(drain(&rx).is_empty());
            assert_eq!(reply(&terminal, &rx, b"\x1b[18t"), [Outbound::Bytes(b"\x1b[8;30;100t".to_vec())]);
        }

        #[test]
        fn size_reports_the_window_during_a_replay() {
            let (terminal, _rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            assert_eq!((terminal.size(), grid(&terminal)), (SIZE, (40, 10)));
            let window = TermSize { cols: 90, ..SIZE };
            terminal.resize(window);
            terminal.replay(Replay::Resize { cols: 30, rows: 8 });
            assert_eq!((terminal.size(), grid(&terminal)), (window, (30, 8)));
            terminal.replay(Replay::End);
            assert_eq!(terminal.size(), window);
        }

        #[test]
        fn sizes_of_zero_or_over_the_limit_keep_the_current_grid() {
            let (terminal, _rx, _events) = setup(16);
            for (cols, rows) in [(0, 24), (1025, 10), (10, 1025), (4096, 256)] {
                terminal.replay(Replay::Begin { cols, rows });
                assert_eq!(grid(&terminal), (80, 24));
                terminal.replay(Replay::Resize { cols: 40, rows: 10 });
                terminal.replay(Replay::Resize { cols, rows });
                assert_eq!(grid(&terminal), (40, 10));
                terminal.replay(Replay::End);
            }
            terminal.replay(Replay::Begin { cols: 1024, rows: 1024 });
            assert_eq!(grid(&terminal), (1024, 1024));
            terminal.replay(Replay::Resize { cols: 2, rows: 2 });
            assert_eq!(grid(&terminal), (2, 2));
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
        }

        #[test]
        fn one_column_becomes_the_minimum() {
            let (terminal, _rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 1, rows: 10 });
            assert_eq!(grid(&terminal), (2, 10));
            terminal.replay(Replay::Resize { cols: 1, rows: 1 });
            assert_eq!(grid(&terminal), (2, 1));
            terminal.feed("中🙂ab".as_bytes());
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
        }

        #[test]
        fn steps_without_a_begin_do_nothing() {
            let (terminal, rx, events) = setup(16);
            terminal.feed(b"shown");
            thread::sleep(Duration::from_millis(20));
            let before = generation(&terminal);
            terminal.replay(Replay::Resize { cols: 40, rows: 10 });
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
            assert_eq!(generation(&terminal), before);
            assert!(emitted(&events).is_empty());
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.replay(Replay::End);
            events.lock().unwrap().clear();
            terminal.replay(Replay::Resize { cols: 40, rows: 10 });
            terminal.replay(Replay::End);
            assert_eq!(grid(&terminal), (80, 24));
            assert!(drain(&rx).is_empty());
            assert!(events.lock().unwrap().is_empty());
        }

        #[test]
        fn replayed_queries_bells_notifications_and_clipboard_writes_have_no_effect() {
            let (terminal, rx, events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            for query in [
                &b"\x1b[c"[..],
                b"\x1b[>c",
                b"\x1b[6n",
                b"\x1b[?2004$p",
                b"\x1b]10;?\x07",
                b"\x1b]11;?\x07",
                b"\x1b[18t",
                b"\x1b[14t",
                b"\x07",
                b"\x1b]9;done\x07",
                b"\x1b]777;notify;CI;passed\x07",
                b"\x1b]52;c;aGVsbG8=\x07",
            ] {
                terminal.feed(query);
            }
            terminal.replay(Replay::End);
            assert!(drain(&rx).is_empty());
            assert_eq!(emitted(&events), [TermEvent::Replay(true), TermEvent::ResetTitle, TermEvent::Replay(false)]);
        }

        #[test]
        fn titles_and_the_working_directory_still_follow_a_replay() {
            let (terminal, _rx, events) = setup(16);
            terminal.feed(b"\x1b]0;before\x07");
            events.lock().unwrap().clear();
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b]0;remote\x07\x1b]7;file://h/srv\x07\x1b]133;C\x07\x1b]133;D;0\x07\x1b[?2026h\x1b]0;held\x07");
            terminal.replay(Replay::End);
            terminal.feed(b"\x1b]0;live\x07");
            assert_eq!(
                emitted(&events),
                [
                    TermEvent::Replay(true),
                    TermEvent::ResetTitle,
                    TermEvent::Title("remote".into()),
                    TermEvent::WorkingDirectory("file://h/srv".into()),
                    TermEvent::CommandStart,
                    TermEvent::CommandEnd(Some(0)),
                    TermEvent::Title("held".into()),
                    TermEvent::Replay(false),
                    TermEvent::Title("live".into()),
                ]
            );
        }

        #[test]
        fn a_begin_inside_a_replay_marks_each_start() {
            let (terminal, _rx, events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b]0;first\x07");
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b]0;second\x07");
            terminal.replay(Replay::End);
            assert_eq!(
                emitted(&events),
                [
                    TermEvent::Replay(true),
                    TermEvent::ResetTitle,
                    TermEvent::Title("first".into()),
                    TermEvent::Replay(true),
                    TermEvent::ResetTitle,
                    TermEvent::Title("second".into()),
                    TermEvent::Replay(false),
                ]
            );
        }

        #[test]
        fn queries_after_the_end_are_answered() {
            let (terminal, rx, events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b[c");
            terminal.replay(Replay::End);
            events.lock().unwrap().clear();
            assert_eq!(reply(&terminal, &rx, b"\x1b[c"), [Outbound::Bytes(b"\x1b[?6c".to_vec())]);
            assert_eq!(reply(&terminal, &rx, b"\x1b[18t"), [Outbound::Bytes(b"\x1b[8;24;80t".to_vec())]);
            terminal.feed(b"\x07");
            assert_eq!(emitted(&events), [TermEvent::Bell]);
        }

        #[test]
        fn no_frame_is_published_during_a_replay_and_one_at_its_end() {
            let (terminal, rx, events) = setup(16);
            terminal.feed(b"shown");
            thread::sleep(Duration::from_millis(20));
            let wakes = Arc::new(AtomicU64::new(0));
            let counter = wakes.clone();
            terminal.set_frame_waker(Some(Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            })));
            let before = generation(&terminal);
            events.lock().unwrap().clear();
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b[?1000h\x1b[?1006h");
            terminal.feed(b"line\r\n".repeat(15).as_slice());
            terminal.feed(b"https://a.example/ more");
            thread::sleep(Duration::from_millis(20));
            terminal.set_palette(Palette::default());
            let key = KeyEvent {
                key: Key::Character("a".into()),
                location: KeyLocation::Standard,
                mods: Mods::empty(),
                state: KeyState::Pressed,
                repeat: false,
                text: Some("a".into()),
                key_without_mods: Key::Character("a".into()),
            };
            assert!(terminal.key(&key));
            assert!(terminal.text("typed"));
            let press = MouseEvent {
                button: MouseButton::Left,
                action: MouseAction::Press,
                col: 1,
                row: 1,
                mods: Mods::empty(),
            };
            assert!(!terminal.mouse(&press));
            terminal.wheel(3, 0, 0, Mods::empty());
            terminal.scroll_display(3);
            assert!(!terminal.jump_prompt(false));
            assert_eq!(terminal.inner.lock().term.grid().display_offset(), 0);
            terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
            terminal.select_update(5, 0, Side::Right);
            assert_eq!(terminal.selection_text(), None);
            terminal.resize(TermSize { cols: 70, ..SIZE });
            assert_eq!(generation(&terminal), before);
            assert_eq!(terminal.link_at(before, 3, 9), None);
            assert_eq!(wakes.load(Ordering::SeqCst), 0);
            assert!(!events.lock().unwrap().contains(&TermEvent::Wakeup));
            assert_eq!(
                drain(&rx),
                [
                    Outbound::Resize(TermSize { cols: 70, ..SIZE }),
                    Outbound::Text(b"a".to_vec()),
                    Outbound::Text(b"typed".to_vec()),
                ]
            );
            terminal.replay(Replay::End);
            assert_eq!(generation(&terminal), before + 1);
            assert_eq!(wakes.load(Ordering::SeqCst), 1);
            let frame = terminal.acquire().unwrap();
            assert_eq!((frame.header().cols, frame.header().display_offset), (70, 0));
            assert_eq!(text(&terminal, 15), "https://a.example/ more");
        }

        #[test]
        fn a_synchronized_update_open_at_a_size_step_or_the_end_is_flushed_without_side_effects() {
            let (terminal, rx, events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b[?1049h\x1b[?2026h\x1b[1;5HA\x1b[1;35HZ\x1b[c\x07");
            terminal.replay(Replay::Resize { cols: 30, rows: 10 });
            assert!(terminal.inner.lock().parser.sync_timeout().sync_timeout().is_none());
            assert_eq!((cell(&terminal, 0, 4), cell(&terminal, 0, 29)), ('A', ' '));
            terminal.feed(b"\x1b[?1049l\x1b[?2026hB\x1b[6n\x1b]9;x\x07");
            terminal.replay(Replay::End);
            assert_eq!(cell(&terminal, 0, 0), 'B');
            assert!(terminal.inner.lock().parser.sync_timeout().sync_timeout().is_none());
            assert!(drain(&rx).is_empty());
            assert_eq!(emitted(&events), [TermEvent::Replay(true), TermEvent::ResetTitle, TermEvent::Replay(false)]);
        }

        #[test]
        fn a_sequence_split_across_the_end_is_completed_live() {
            let (terminal, rx, _events) = setup(16);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\x1b[");
            terminal.replay(Replay::End);
            assert_eq!(reply(&terminal, &rx, b"c"), [Outbound::Bytes(b"\x1b[?6c".to_vec())]);
            terminal.replay(Replay::Begin { cols: 40, rows: 10 });
            terminal.feed(b"\xe4\xb8");
            terminal.replay(Replay::End);
            terminal.feed(b"\xad");
            assert_eq!(cell(&terminal, 0, 0), '中');
        }
    }
}
