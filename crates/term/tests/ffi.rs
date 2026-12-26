//! Exercise the C ABI from Swift-like callers. Pass pointers between threads as usize. Bound
//! waits and release parked callbacks, clear the waker and join workers before freeing its
//! context, including on assertion failure.

use std::ffi::c_void;
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rokan_term::ffi::*;
use rokan_term::frame::FRAME_LAYOUT_VERSION;
use rokan_term::input::NamedKey;
use rokan_term::palette::Palette;
use rokan_term::session::{Outbound, OutboundRx, TermEvent, TermSize, Terminal, TryRecv, outbound_channel};

const ESCAPE: u32 = NamedKey::Escape as u32;

const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

const CTRL: u32 = 2;

fn setup() -> (Arc<Terminal>, OutboundRx) {
    let (tx, rx) = outbound_channel(64);
    (Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {})), rx)
}

fn drain(rx: &OutboundRx) -> Vec<Outbound> {
    let mut out = Vec::new();
    while let TryRecv::Msg(msg) = rx.try_recv() {
        out.push(msg);
    }
    out
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(5), "condition not reached within 5 s");
        thread::sleep(Duration::from_millis(1));
    }
}

fn row_text(frame: *const RokanFrame, row: usize) -> String {
    let header = unsafe { &*frame };
    let cols = usize::from(header.cols);
    let cells = unsafe { slice::from_raw_parts(header.cells, cols * usize::from(header.rows)) };
    cells[row * cols..][..cols].iter().map(|cell| char::from_u32(cell.ch).unwrap()).collect()
}

fn frame_showing(t: *mut RokanTerm, prefix: &str) -> *const RokanFrame {
    let mut frame = unsafe { rokan_term_acquire(t) };
    wait_for(|| {
        if row_text(frame, 0).starts_with(prefix) {
            return true;
        }
        unsafe { rokan_frame_release(frame) };
        frame = unsafe { rokan_term_acquire(t) };
        false
    });
    frame
}

fn taken(string: RokanString) -> Option<Vec<u8>> {
    let bytes = (!string.ptr.is_null()).then(|| unsafe { slice::from_raw_parts(string.ptr, string.len) }.to_vec());
    unsafe { rokan_string_free(string) };
    bytes
}

fn key_event(named_key: u32, chars: &[u8]) -> RokanKeyEvent {
    RokanKeyEvent {
        named_key,
        chars: chars.as_ptr(),
        chars_len: chars.len(),
        chars_unmodified: chars.as_ptr(),
        chars_unmodified_len: chars.len(),
        text: chars.as_ptr(),
        text_len: chars.len(),
        mods: 0,
        location: 0,
        state: 0,
        repeat: 0,
    }
}

fn mouse_event(button: u8, action: u8, mods: u32) -> RokanMouseEvent {
    RokanMouseEvent {
        button,
        action,
        col: 1,
        row: 1,
        mods,
    }
}

#[test]
fn paste_roundtrip() {
    let (terminal, rx) = setup();
    let t = into_raw(terminal.clone());
    assert!(unsafe { rokan_term_paste(t, b"hi".as_ptr(), 2) });
    let echo = drain(&rx);
    assert_eq!(echo, [Outbound::Text(b"hi".to_vec())]);
    let Outbound::Text(bytes) = &echo[0] else { unreachable!() };
    terminal.feed(bytes);
    unsafe { rokan_frame_release(frame_showing(t, "hi")) };
    unsafe { rokan_term_release(t) };
}

#[test]
fn frame_outlives_handle() {
    let (terminal, _rx) = setup();
    terminal.feed(b"ok");
    let weak = Arc::downgrade(&terminal);
    let t = into_raw(terminal);
    let frame = frame_showing(t, "ok");
    unsafe { rokan_term_release(t) };
    wait_for(|| weak.strong_count() == 0);
    let header = unsafe { &*frame };
    assert_eq!((header.layout_version, header.cols, header.rows), (FRAME_LAYOUT_VERSION, 80, 24));
    assert!(row_text(frame, 0).starts_with("ok"));
    unsafe { rokan_frame_release(frame) };
}

#[test]
fn closed_acquire_is_null() {
    let (terminal, _rx) = setup();
    let t = into_raw(terminal.clone());
    let frame = unsafe { rokan_term_acquire(t) };
    terminal.close();
    assert!(unsafe { rokan_term_acquire(t) }.is_null());
    assert_eq!(unsafe { &*frame }.layout_version, FRAME_LAYOUT_VERSION);
    unsafe { rokan_frame_release(frame) };
    unsafe { rokan_term_release(t) };
}

#[test]
fn null_handle_is_noop() {
    let null = ptr::null_mut();
    let key = key_event(0, b"a");
    let mouse = mouse_event(0, 0, 0);
    unsafe {
        rokan_term_retain(null);
        rokan_term_release(null);
        assert!(rokan_term_acquire(null).is_null());
        rokan_frame_release(ptr::null());
        rokan_term_resize(null, 10, 10, 8, 16);
        rokan_term_scroll(null, 3);
        rokan_term_scroll_to_bottom(null);
        assert!(!rokan_term_jump_prompt(null, true));
        assert!(!rokan_term_key(null, &key));
        assert!(!rokan_term_text(null, b"a".as_ptr(), 1));
        assert!(!rokan_term_paste(null, b"a".as_ptr(), 1));
        assert!(!rokan_term_insert(null, b"a".as_ptr(), 1));
        assert_eq!(rokan_term_typed(null), 0);
        rokan_term_focus(null, true);
        assert!(!rokan_term_mouse(null, &mouse));
        rokan_term_wheel(null, 1, 0, 0, 0);
        rokan_term_select_start(null, 0, 0, 0, 0);
        rokan_term_select_update(null, 1, 0, 1);
        rokan_term_select_clear(null);
        assert!(!rokan_term_search(null, b"a".as_ptr(), 1));
        assert!(!rokan_term_search_next(null, true));
        rokan_term_search_clear(null);
        assert_eq!(taken(rokan_term_selection_text(null)), None);
        assert_eq!(taken(rokan_term_link_at(null, 1, 0, 0)), None);
        rokan_string_free(RokanString { ptr: ptr::null_mut(), len: 0 });
        rokan_term_set_waker(null, Some(wake), ptr::null_mut());
        assert!(!rokan_term_is_closed(null));
    }
    let (terminal, rx) = setup();
    let t = into_raw(terminal);
    assert!(!unsafe { rokan_term_key(t, ptr::null()) });
    assert!(!unsafe { rokan_term_mouse(t, ptr::null()) });
    assert!(drain(&rx).is_empty());
    unsafe { rokan_term_release(t) };
}

#[test]
fn null_with_length_is_rejected() {
    let (terminal, rx) = setup();
    terminal.feed(b"abc");
    let t = into_raw(terminal);
    let mut key = key_event(0, b"a");
    key.chars = ptr::null();
    let mut text_key = key_event(0, b"a");
    text_key.text = ptr::null();
    unsafe {
        assert!(!rokan_term_text(t, ptr::null(), 1));
        assert!(!rokan_term_paste(t, ptr::null(), 1));
        assert!(!rokan_term_insert(t, ptr::null(), 1));
        assert!(!rokan_term_key(t, &key));
        assert!(!rokan_term_key(t, &text_key));
        assert!(rokan_term_search(t, b"b".as_ptr(), 1));
        assert!(!rokan_term_search(t, ptr::null(), 1));
        assert!(rokan_term_search_next(t, true));
        assert!(rokan_term_search(t, ptr::null(), 0));
        assert!(!rokan_term_search_next(t, true));
    }
    assert!(drain(&rx).is_empty());
    let mut no_text = key_event(0, b"a");
    no_text.text = ptr::null();
    no_text.text_len = 0;
    assert!(!unsafe { rokan_term_key(t, &no_text) });
    assert!(unsafe { rokan_term_key(t, &key_event(0, b"a")) });
    assert_eq!(drain(&rx), [Outbound::Text(b"a".to_vec())]);
    let mut named_chars = key_event(ESCAPE, b"\x1b");
    named_chars.chars = ptr::null();
    let mut named_unmodified = key_event(ESCAPE, b"\x1b");
    named_unmodified.chars_unmodified = ptr::null();
    let mut named_text = key_event(ESCAPE, b"\x1b");
    named_text.text = ptr::null();
    for key in [&named_chars, &named_unmodified, &named_text] {
        assert!(!unsafe { rokan_term_key(t, key) });
    }
    assert!(drain(&rx).is_empty());
    assert!(unsafe { rokan_term_key(t, &key_event(ESCAPE, b"\x1b")) });
    assert_eq!(drain(&rx), [Outbound::Bytes(b"\x1b".to_vec())]);
    unsafe { rokan_term_release(t) };
}

struct PanicOnDrop;

impl Drop for PanicOnDrop {
    fn drop(&mut self) {
        panic!("payload drop");
    }
}

#[test]
fn panicking_waker_does_not_unwind() {
    let (terminal, rx) = setup();
    rx.set_waker(Box::new(|| std::panic::panic_any(PanicOnDrop)));
    let t = into_raw(terminal);
    unsafe { rokan_term_resize(t, 90, 20, 8, 16) };
    assert!(matches!(rx.try_recv(), TryRecv::Msg(Outbound::Resize(TermSize { cols: 90, rows: 20, .. }))));
    unsafe { rokan_term_release(t) };
}

#[test]
fn unknown_enum_rejected() {
    let (terminal, rx) = setup();
    terminal.feed(b"abc\x1b[?1000h\x1b[?1006h");
    let t = into_raw(terminal);
    let invalid_keys = [
        RokanKeyEvent {
            named_key: 77,
            ..key_event(0, b"a")
        },
        RokanKeyEvent {
            mods: 16,
            ..key_event(0, b"a")
        },
        RokanKeyEvent {
            location: 4,
            ..key_event(0, b"a")
        },
        RokanKeyEvent {
            state: 2,
            ..key_event(0, b"a")
        },
    ];
    for key in &invalid_keys {
        assert!(!unsafe { rokan_term_key(t, key) });
    }
    unsafe {
        assert!(!rokan_term_mouse(t, &mouse_event(4, 0, 0)));
        assert!(!rokan_term_mouse(t, &mouse_event(0, 3, 0)));
        assert!(!rokan_term_mouse(t, &mouse_event(0, 0, 256)));
        assert!(drain(&rx).is_empty());
        assert!(rokan_term_mouse(t, &mouse_event(0, 0, CTRL)));
        drain(&rx);
        rokan_term_wheel(t, 1, 0, 0, 1 << 4);
        assert!(drain(&rx).is_empty());
        rokan_term_wheel(t, 1, 0, 0, 0);
        assert!(!drain(&rx).is_empty());
        rokan_term_select_start(t, 4, 0, 0, 0);
        rokan_term_select_start(t, 0, 0, 0, 2);
        assert_eq!(taken(rokan_term_selection_text(t)), None);
        rokan_term_release(t);
    }
}

#[test]
fn concurrent_handles_and_frames() {
    let (terminal, _rx) = setup();
    let weak: Weak<Terminal> = Arc::downgrade(&terminal);
    let feeder = terminal.clone();
    let t = into_raw(terminal) as usize;
    let [a, b, c] = [(); 3].map(|_| {
        unsafe { rokan_term_retain(t as *mut RokanTerm) };
        t
    });
    let feeding = thread::spawn(move || {
        while !feeder.is_closed() {
            feeder.feed(b"line\r\n");
        }
    });
    let (frames_tx, frames_rx) = mpsc::channel::<usize>();
    let (handed_tx, handed_rx) = mpsc::channel::<()>();
    let acquiring = thread::spawn(move || {
        let t = a as *mut RokanTerm;
        let mut count = 0usize;
        loop {
            let frame = unsafe { rokan_term_acquire(t) };
            if frame.is_null() {
                break;
            }
            if count.is_multiple_of(4) {
                frames_tx.send(frame as usize).unwrap();
            } else {
                unsafe { rokan_frame_release(frame) };
            }
            count += 1;
        }
        unsafe { rokan_term_release(t) };
        count
    });
    let closing = thread::spawn(move || {
        handed_rx.recv().unwrap();
        thread::sleep(Duration::from_millis(50));
        let t = b as *mut RokanTerm;
        unsafe { &*t }.close();
        unsafe { rokan_term_release(t) };
    });
    let releasing = thread::spawn(move || {
        let t = c as *mut RokanTerm;
        let mut released = 0usize;
        for frame in frames_rx {
            let frame = frame as *const RokanFrame;
            assert_eq!(unsafe { &*frame }.layout_version, FRAME_LAYOUT_VERSION);
            unsafe { rokan_frame_release(frame) };
            if released == 0 {
                handed_tx.send(()).unwrap();
            }
            released += 1;
        }
        unsafe { rokan_term_release(t) };
        released
    });
    closing.join().unwrap();
    feeding.join().unwrap();
    let acquired = acquiring.join().unwrap();
    let released = releasing.join().unwrap();
    assert!(acquired > 0 && released > 0);
    unsafe { rokan_term_release(t as *mut RokanTerm) };
    wait_for(|| weak.strong_count() == 0);
}

#[test]
fn resize_via_c_reaches_outbound() {
    let (terminal, rx) = setup();
    let t = into_raw(terminal);
    unsafe { rokan_term_resize(t, 100, 30, 9, 18) };
    assert_eq!(
        drain(&rx),
        [Outbound::Resize(TermSize {
            cols: 100,
            rows: 30,
            cell_width: 9,
            cell_height: 18,
        })]
    );
    unsafe { rokan_term_release(t) };
}

#[test]
fn strings_free() {
    let (terminal, _rx) = setup();
    terminal.feed(b"\x1b]8;;https://example.com/a\x1b\\link\x1b]8;;\x1b\\ plain");
    let t = into_raw(terminal);
    let link_at = |col, row| {
        let frame = unsafe { rokan_term_acquire(t) };
        let generation = unsafe { (*frame).generation };
        unsafe { rokan_frame_release(frame) };
        taken(unsafe { rokan_term_link_at(t, generation, col, row) })
    };
    let mut link = None;
    wait_for(|| {
        link = link_at(0, 0);
        link.is_some()
    });
    assert_eq!(link.as_deref(), Some(&b"https://example.com/a"[..]));
    assert_eq!(link_at(6, 0), None);
    unsafe {
        assert_eq!(taken(rokan_term_link_at(t, 0, 0, 0)), None);
        assert_eq!(taken(rokan_term_selection_text(t)), None);
        rokan_term_select_start(t, 0, 0, 0, 0);
        rokan_term_select_update(t, 3, 0, 1);
        assert_eq!(taken(rokan_term_selection_text(t)).as_deref(), Some(&b"link"[..]));
        rokan_term_select_clear(t);
        assert_eq!(taken(rokan_term_selection_text(t)), None);
        rokan_term_release(t);
    }
}

#[test]
fn named_key_values_match_header() {
    let header = include_str!("../include/rokan_term.h");
    let mut entries: Vec<(String, u32)> = header
        .lines()
        .filter_map(|line| {
            let (name, value) = line.trim().strip_prefix("ROKAN_KEY_")?.split_once(" = ")?;
            Some((name.to_owned(), value.trim_end_matches(',').parse().unwrap()))
        })
        .collect();
    let mut declared: Vec<(String, u32)> = NamedKey::ALL
        .iter()
        .map(|key| {
            let mut name = String::new();
            for (i, c) in format!("{key:?}").chars().enumerate() {
                if i > 0 && c.is_ascii_uppercase() {
                    name.push('_');
                }
                name.push(c.to_ascii_uppercase());
            }
            (name, *key as u32)
        })
        .collect();
    entries.sort();
    declared.sort();
    assert_eq!(entries, declared);
    for key in NamedKey::ALL {
        assert_eq!(named_key(*key as u32), Some(*key));
    }
    let max = NamedKey::ALL.iter().map(|key| *key as u32).max().unwrap();
    assert_eq!(named_key(0), None);
    assert_eq!(named_key(max + 1), None);
}

#[derive(Default)]
struct Park {
    armed: AtomicBool,
    entered: AtomicBool,
    left: AtomicBool,
    released: Mutex<bool>,
    opened: Condvar,
}

impl Park {
    fn hold(&self) {
        if !self.armed.load(Ordering::SeqCst) {
            return;
        }
        self.entered.store(true, Ordering::SeqCst);
        let released = self.released.lock().unwrap();
        drop(self.opened.wait_timeout_while(released, Duration::from_secs(5), |released| !*released).unwrap());
        self.left.store(true, Ordering::SeqCst);
    }

    fn left(&self) -> bool {
        self.left.load(Ordering::SeqCst)
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn wait_entered(&self) {
        wait_for(|| self.entered.load(Ordering::SeqCst));
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.opened.notify_all();
    }
}

#[derive(Default)]
struct Ctx {
    calls: AtomicU32,
    stop: AtomicBool,
    waker: Park,
    wakeup: Park,
    outbound: Park,
}

extern "C" fn wake(ctx: *mut c_void) {
    let ctx = unsafe { &*ctx.cast::<Ctx>() };
    ctx.calls.fetch_add(1, Ordering::SeqCst);
    ctx.waker.hold();
}

struct Fixture {
    terminal: Arc<Terminal>,
    t: usize,
    ctx: Arc<Ctx>,
    threads: Vec<thread::JoinHandle<()>>,
    _rx: OutboundRx,
}

fn fixture() -> Fixture {
    let ctx = Arc::new(Ctx::default());
    let (tx, rx) = outbound_channel(64);
    let events = ctx.clone();
    let events = move |event| {
        if event == TermEvent::Wakeup {
            events.wakeup.hold();
        }
    };
    let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(events));
    let outbound = ctx.clone();
    rx.set_waker(Box::new(move || outbound.outbound.hold()));
    let fixture = Fixture {
        t: into_raw(terminal.clone()) as usize,
        terminal,
        ctx,
        threads: Vec::new(),
        _rx: rx,
    };
    unsafe { rokan_term_set_waker(fixture.raw(), Some(wake), fixture.context()) };
    fixture
}

impl Fixture {
    fn raw(&self) -> *mut RokanTerm {
        self.t as *mut RokanTerm
    }

    fn context(&self) -> *mut c_void {
        Arc::as_ptr(&self.ctx).cast_mut().cast()
    }

    fn calls(&self) -> u32 {
        self.ctx.calls.load(Ordering::SeqCst)
    }

    fn spawn(&mut self, work: impl FnOnce() + Send + 'static) {
        self.threads.push(thread::spawn(work));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for park in [&self.ctx.waker, &self.ctx.wakeup, &self.ctx.outbound] {
            park.release();
        }
        unsafe { rokan_term_set_waker(self.raw(), None, ptr::null_mut()) };
        self.ctx.stop.store(true, Ordering::SeqCst);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        unsafe { rokan_term_release(self.raw()) };
    }
}

fn generation(t: *mut RokanTerm) -> u64 {
    let frame = unsafe { rokan_term_acquire(t) };
    let generation = unsafe { (*frame).generation };
    unsafe { rokan_frame_release(frame) };
    generation
}

fn publish(terminal: &Terminal, bytes: &[u8]) {
    terminal.feed(bytes);
    terminal.flush_pending();
}

#[test]
fn waker_called_after_publish() {
    let fx = fixture();
    let seen = generation(fx.raw());
    publish(&fx.terminal, b"x");
    wait_for(|| fx.calls() == 1);
    assert!(generation(fx.raw()) > seen);
}

#[test]
fn waker_once_per_acquire() {
    let fx = fixture();
    for bytes in [b"a", b"b", b"c"] {
        publish(&fx.terminal, bytes);
    }
    wait_for(|| fx.calls() > 0);
    assert_eq!(fx.calls(), 1);
}

#[test]
fn waker_cleared_stops_calls() {
    let fx = fixture();
    publish(&fx.terminal, b"a");
    wait_for(|| fx.calls() == 1);
    unsafe { rokan_term_set_waker(fx.raw(), None, ptr::null_mut()) };
    publish(&fx.terminal, b"b");
    generation(fx.raw());
    publish(&fx.terminal, b"c");
    assert_eq!(fx.calls(), 1);
}

#[test]
fn close_wakes_once_then_never() {
    let fx = fixture();
    assert!(!unsafe { rokan_term_is_closed(fx.raw()) });
    fx.terminal.close();
    assert_eq!(fx.calls(), 1);
    assert!(unsafe { rokan_term_is_closed(fx.raw()) });
    publish(&fx.terminal, b"a");
    unsafe { rokan_term_set_waker(fx.raw(), Some(wake), fx.context()) };
    publish(&fx.terminal, b"b");
    assert_eq!(fx.calls(), 1);
}

#[test]
fn close_racing_publish() {
    let mut fx = fixture();
    let (terminal, ctx, t) = (fx.terminal.clone(), fx.ctx.clone(), fx.t);
    fx.spawn(move || {
        while !ctx.stop.load(Ordering::SeqCst) {
            terminal.feed(b"line\r\n");
            let frame = unsafe { rokan_term_acquire(t as *mut RokanTerm) };
            unsafe { rokan_frame_release(frame) };
        }
    });
    wait_for(|| fx.calls() > 0);
    let terminal = fx.terminal.clone();
    thread::spawn(move || terminal.close()).join().unwrap();
    let after = fx.calls();
    thread::sleep(Duration::from_millis(50));
    assert_eq!(fx.calls(), after);
}

#[test]
fn close_quiets_waker() {
    let mut fx = fixture();
    fx.ctx.wakeup.arm();
    let (published_tx, published_rx) = mpsc::channel();
    let t = fx.t;
    fx.spawn(move || {
        unsafe { rokan_term_resize(t as *mut RokanTerm, 90, 20, 8, 16) };
        published_tx.send(()).unwrap();
    });
    fx.ctx.wakeup.wait_entered();
    fx.ctx.outbound.arm();
    let (closed_tx, closed_rx) = mpsc::channel();
    let terminal = fx.terminal.clone();
    fx.spawn(move || {
        terminal.close();
        closed_tx.send(()).unwrap();
    });
    fx.ctx.outbound.wait_entered();
    fx.ctx.wakeup.release();
    published_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    fx.ctx.outbound.release();
    closed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(fx.calls(), 1);
    publish(&fx.terminal, b"x");
    assert_eq!(fx.calls(), 1);
}

#[test]
fn concurrent_close_quiet() {
    let mut fx = fixture();
    fx.ctx.waker.arm();
    let start = Arc::new(Barrier::new(2));
    let (closed_tx, closed_rx) = mpsc::channel();
    for _ in 0..2 {
        let (terminal, start, closed_tx) = (fx.terminal.clone(), start.clone(), closed_tx.clone());
        fx.spawn(move || {
            start.wait();
            terminal.close();
            closed_tx.send(()).unwrap();
        });
    }
    fx.ctx.waker.wait_entered();
    assert!(closed_rx.recv_timeout(Duration::from_millis(100)).is_err());
    fx.ctx.waker.release();
    for _ in 0..2 {
        closed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    assert_eq!(fx.calls(), 1);
    publish(&fx.terminal, b"x");
    unsafe { rokan_term_set_waker(fx.raw(), Some(wake), fx.context()) };
    publish(&fx.terminal, b"y");
    assert_eq!(fx.calls(), 1);
}

#[test]
fn second_close_waits() {
    let mut fx = fixture();
    fx.ctx.waker.arm();
    let terminal = fx.terminal.clone();
    fx.spawn(move || terminal.close());
    fx.ctx.waker.wait_entered();
    let (closed_tx, closed_rx) = mpsc::channel();
    let terminal = fx.terminal.clone();
    fx.spawn(move || {
        terminal.close();
        closed_tx.send(()).unwrap();
    });
    assert!(closed_rx.recv_timeout(Duration::from_millis(100)).is_err());
    fx.ctx.waker.release();
    closed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(fx.calls(), 1);
}

#[test]
fn clear_waits_for_running_callback() {
    let mut fx = fixture();
    fx.ctx.waker.arm();
    let terminal = fx.terminal.clone();
    fx.spawn(move || publish(&terminal, b"x"));
    fx.ctx.waker.wait_entered();
    let (cleared_tx, cleared_rx) = mpsc::channel();
    let (t, ctx) = (fx.t, fx.ctx.clone());
    fx.spawn(move || {
        unsafe { rokan_term_set_waker(t as *mut RokanTerm, None, ptr::null_mut()) };
        cleared_tx.send(ctx.waker.left()).unwrap();
    });
    assert!(cleared_rx.recv_timeout(Duration::from_millis(100)).is_err());
    fx.ctx.waker.release();
    assert_eq!(cleared_rx.recv_timeout(Duration::from_secs(5)), Ok(true));
}

#[test]
fn second_close_waits_for_outbound_waker() {
    let mut fx = fixture();
    fx.ctx.outbound.arm();
    let terminal = fx.terminal.clone();
    fx.spawn(move || terminal.close());
    fx.ctx.outbound.wait_entered();
    let (closed_tx, closed_rx) = mpsc::channel();
    let (terminal, ctx) = (fx.terminal.clone(), fx.ctx.clone());
    fx.spawn(move || {
        terminal.close();
        closed_tx.send(ctx.outbound.left()).unwrap();
    });
    assert!(closed_rx.recv_timeout(Duration::from_millis(100)).is_err());
    fx.ctx.outbound.release();
    assert_eq!(closed_rx.recv_timeout(Duration::from_secs(5)), Ok(true));
    assert_eq!(fx.calls(), 1);
}

#[test]
fn outbound_waker_may_close() {
    let (tx, rx) = outbound_channel(64);
    let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(|_| {}));
    let calls = Arc::new(AtomicU32::new(0));
    let counter = calls.clone();
    terminal.set_frame_waker(Some(Box::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    })));
    let weak = Arc::downgrade(&terminal);
    rx.set_waker(Box::new(move || {
        if let Some(terminal) = weak.upgrade() {
            terminal.close();
        }
    }));
    let (closed_tx, closed_rx) = mpsc::channel();
    let closing = terminal.clone();
    thread::spawn(move || {
        closing.close();
        closed_tx.send(()).unwrap();
    });
    closed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(terminal.is_closed());
    assert!(terminal.acquire().is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn claimed_wake_released_after_close() {
    let mut fx = fixture();
    fx.ctx.wakeup.arm();
    let (published_tx, published_rx) = mpsc::channel();
    let t = fx.t;
    fx.spawn(move || {
        unsafe { rokan_term_resize(t as *mut RokanTerm, 90, 20, 8, 16) };
        published_tx.send(()).unwrap();
    });
    fx.ctx.wakeup.wait_entered();
    fx.terminal.close();
    assert_eq!(fx.calls(), 1);
    fx.ctx.wakeup.release();
    published_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(fx.calls(), 1);
}

#[test]
fn close_waits_for_running_callback() {
    let mut fx = fixture();
    fx.ctx.waker.arm();
    let terminal = fx.terminal.clone();
    fx.spawn(move || publish(&terminal, b"x"));
    fx.ctx.waker.wait_entered();
    let (closed_tx, closed_rx) = mpsc::channel();
    let terminal = fx.terminal.clone();
    fx.spawn(move || {
        terminal.close();
        closed_tx.send(()).unwrap();
    });
    let until = Instant::now() + Duration::from_millis(100);
    while Instant::now() < until {
        assert!(!unsafe { rokan_term_is_closed(fx.raw()) });
        thread::yield_now();
    }
    fx.ctx.waker.release();
    closed_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(unsafe { rokan_term_is_closed(fx.raw()) });
    assert_eq!(fx.calls(), 2);
}
