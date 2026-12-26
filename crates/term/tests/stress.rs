//! Stress public terminal and frame APIs with reproducible floods. Synchronize helpers after
//! the first chunk so fast parsing cannot bypass concurrency. Bound waits to expose deadlocks
//! and use scroll_to_bottom to force a publish past the feed throttle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use rokan_term::corpus::{MIXED_ANSI_10MB_SHA256, MIXED_ANSI_SEED, fixtures, mixed_ansi};
use rokan_term::frame::{Cell, FRAME_LAYOUT_VERSION, Frame};
use rokan_term::interact::{SelectionKind, Side};
use rokan_term::palette::Palette;
use rokan_term::session::{OutboundRx, TermSize, Terminal, outbound_channel};
use sha2::{Digest, Sha256};

const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

const LIMIT: Duration = Duration::from_secs(60);

fn setup(size: TermSize, scrollback: usize) -> (Arc<Terminal>, OutboundRx) {
    let (tx, rx) = outbound_channel(64);
    (Terminal::new(size, Palette::default(), scrollback, tx, Box::new(|_| {})), rx)
}

fn within(test: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        test();
        let _ = tx.send(());
    });
    if rx.recv_timeout(LIMIT) == Err(RecvTimeoutError::Timeout) {
        panic!("not finished within {LIMIT:?}");
    }
    if let Err(payload) = handle.join() {
        std::panic::resume_unwind(payload);
    }
}

fn rng(seed: u64) -> impl FnMut() -> u64 {
    let mut state = seed | 1;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    }
}

fn text(frame: &Frame, offset: u32, len: u32) -> &str {
    let bytes = frame
        .strings()
        .get(offset as usize..offset as usize + len as usize)
        .expect("string range inside the frame");
    std::str::from_utf8(bytes).expect("frame strings are UTF-8")
}

fn check(frame: &Frame) {
    let header = frame.header();
    let (cols, rows) = (usize::from(header.cols), usize::from(header.rows));
    assert_eq!(header.layout_version, FRAME_LAYOUT_VERSION);
    assert!(cols >= 2 && rows >= 1, "size {cols}x{rows}");
    assert_eq!(frame.cells().len(), cols * rows);
    assert_eq!(frame.row_generations().len(), rows);
    assert_eq!(
        [
            header.row_generations as usize,
            header.cells as usize,
            header.extras as usize,
            header.links as usize,
            header.strings as usize
        ],
        [
            frame.row_generations().as_ptr() as usize,
            frame.cells().as_ptr() as usize,
            frame.extras().as_ptr() as usize,
            frame.links().as_ptr() as usize,
            frame.strings().as_ptr() as usize
        ]
    );
    assert_eq!(
        [header.extras_len, header.links_len, header.strings_len].map(|len| len as usize),
        [frame.extras().len(), frame.links().len(), frame.strings().len()]
    );
    assert!(frame.row_generations().iter().all(|&generation| generation <= header.generation));
    assert!(header.display_offset <= header.history_size);
    for cell in frame.cells() {
        assert!(char::from_u32(cell.ch).is_some(), "invalid char {:#x}", cell.ch);
        assert!(cell.extra as usize <= frame.extras().len());
    }
    for extra in frame.extras() {
        text(frame, extra.zerowidth_offset, extra.zerowidth_len);
        assert!(extra.link as usize <= frame.links().len());
    }
    for link in frame.links() {
        text(frame, link.uri_offset, link.uri_len);
    }
    let cursor = header.cursor;
    if cursor.shape == 0 {
        assert_eq!((cursor.col, cursor.row), (0, 0));
    } else {
        assert!(usize::from(cursor.col) < cols && usize::from(cursor.row) < rows);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Resolved {
    ch: u32,
    fg: u32,
    bg: u32,
    flags: u32,
    zerowidth: String,
    link: Option<String>,
    underline_color: Option<u32>,
}

fn zerowidth<'a>(frame: &'a Frame, cell: &Cell) -> &'a str {
    cell.extra.checked_sub(1).map_or("", |index| {
        let extra = frame.extras()[index as usize];
        text(frame, extra.zerowidth_offset, extra.zerowidth_len)
    })
}

fn resolved(frame: &Frame, cell: &Cell) -> Resolved {
    let extra = cell.extra.checked_sub(1).map(|index| frame.extras()[index as usize]);
    let link = extra.and_then(|extra| extra.link.checked_sub(1)).map(|index| {
        let link = frame.links()[index as usize];
        text(frame, link.uri_offset, link.uri_len).to_owned()
    });
    Resolved {
        ch: cell.ch,
        fg: cell.fg,
        bg: cell.bg,
        flags: cell.flags,
        zerowidth: zerowidth(frame, cell).to_owned(),
        link,
        underline_color: extra.map(|extra| extra.underline_color),
    }
}

#[test]
fn flood_with_resize() {
    within(|| {
        let (terminal, _rx) = setup(SIZE, 1000);
        let corpus = mixed_ansi(MIXED_ANSI_SEED, 10 << 20);
        assert_eq!(corpus.len(), 10 << 20);
        let digest: String = Sha256::digest(&corpus).iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(digest, MIXED_ANSI_10MB_SHA256);
        let (first, rest) = corpus.split_at(4096);
        let done = AtomicBool::new(false);
        let started = Barrier::new(3);
        thread::scope(|scope| {
            scope.spawn(|| {
                terminal.feed(first);
                started.wait();
                for chunk in rest.chunks(4096) {
                    terminal.feed(chunk);
                }
                done.store(true, Ordering::SeqCst);
            });
            scope.spawn(|| {
                let mut next = rng(1);
                terminal.resize(TermSize { cols: 0, rows: 0, ..SIZE });
                started.wait();
                while !done.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                    let (cols, rows) = if next().is_multiple_of(8) {
                        (0, 0)
                    } else {
                        ((next() % 300) as u16, (next() % 100) as u16)
                    };
                    terminal.resize(TermSize { cols, rows, ..SIZE });
                }
            });
            scope.spawn(|| {
                check(&terminal.acquire().expect("open terminal has a frame"));
                started.wait();
                while !done.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(8));
                    check(&terminal.acquire().expect("open terminal has a frame"));
                }
            });
        });
        check(&terminal.acquire().unwrap());
    });
}

#[test]
fn flood_with_close() {
    within(|| {
        let (terminal, _rx) = setup(SIZE, 1000);
        let corpus = mixed_ansi(MIXED_ANSI_SEED, 4 << 20);
        let (first, second) = corpus.split_at(corpus.len() / 2);
        let closed = AtomicBool::new(false);
        let held = &Barrier::new(2);
        thread::scope(|scope| {
            scope.spawn(|| {
                for chunk in first.chunks(4096) {
                    terminal.feed(chunk);
                }
                let frame = terminal.acquire().expect("frame before close");
                terminal.close();
                closed.store(true, Ordering::SeqCst);
                assert!(terminal.acquire().is_none());
                scope.spawn(move || {
                    held.wait();
                    check(&frame);
                    drop(frame);
                });
                for chunk in second.chunks(4096) {
                    terminal.feed(chunk);
                }
                held.wait();
                assert!(terminal.acquire().is_none());
            });
            scope.spawn(|| {
                while !closed.load(Ordering::SeqCst) {
                    if let Some(frame) = terminal.acquire() {
                        check(&frame);
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                assert!(terminal.acquire().is_none());
            });
        });
    });
}

#[test]
fn many_sessions_with_scrollback() {
    within(|| {
        thread::scope(|scope| {
            for index in 0..8u64 {
                scope.spawn(move || {
                    let (terminal, _rx) = setup(SIZE, 2000);
                    let corpus = mixed_ansi(MIXED_ANSI_SEED + index, 1 << 20);
                    let (first, rest) = corpus.split_at(4096);
                    let done = AtomicBool::new(false);
                    let started = Barrier::new(3);
                    thread::scope(|scope| {
                        scope.spawn(|| {
                            terminal.feed(first);
                            started.wait();
                            for chunk in rest.chunks(4096) {
                                terminal.feed(chunk);
                            }
                            done.store(true, Ordering::SeqCst);
                        });
                        scope.spawn(|| {
                            check(&terminal.acquire().expect("open terminal has a frame"));
                            started.wait();
                            while !done.load(Ordering::SeqCst) {
                                thread::sleep(Duration::from_millis(8));
                                check(&terminal.acquire().expect("open terminal has a frame"));
                            }
                        });
                        scope.spawn(|| {
                            let mut next = rng(index + 1);
                            terminal.scroll_display((next() % 101) as i32 - 50);
                            started.wait();
                            while !done.load(Ordering::SeqCst) {
                                thread::sleep(Duration::from_millis(2));
                                terminal.scroll_display((next() % 101) as i32 - 50);
                            }
                        });
                    });
                    check(&terminal.acquire().unwrap());
                });
            }
        });
    });
}

#[test]
fn generation_skip_is_safe() {
    within(|| {
        let (terminal, _rx) = setup(SIZE, 1000);
        let corpus = mixed_ansi(MIXED_ANSI_SEED, 128 << 10);
        let cells = usize::from(SIZE.cols) * usize::from(SIZE.rows);
        let mut screen: Vec<Option<Resolved>> = vec![None; cells];
        let mut drawn = 0;
        let mut draw = |frame: &Frame| {
            check(frame);
            let cols = usize::from(frame.header().cols);
            assert_eq!(frame.cells().len(), cells);
            let rows = screen.chunks_exact_mut(cols).zip(frame.cells().chunks_exact(cols));
            for ((copy, line), &generation) in rows.zip(frame.row_generations()) {
                if generation > drawn {
                    for (copied, cell) in copy.iter_mut().zip(line) {
                        *copied = Some(resolved(frame, cell));
                    }
                }
            }
            drawn = frame.header().generation;
            for (index, cell) in frame.cells().iter().enumerate() {
                assert_eq!(screen[index].as_ref(), Some(&resolved(frame, cell)), "cell {index} at generation {drawn}");
            }
        };
        let done = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                for chunk in corpus.chunks(64) {
                    terminal.feed(chunk);
                    thread::sleep(Duration::from_millis(1));
                }
                done.store(true, Ordering::SeqCst);
            });
            while !done.load(Ordering::SeqCst) {
                draw(&terminal.acquire().unwrap());
                thread::sleep(Duration::from_millis(50));
            }
        });
        terminal.scroll_to_bottom();
        draw(&terminal.acquire().unwrap());
    });
}

#[test]
fn fixtures_match_expectations() {
    let fixtures = fixtures();
    assert!(!fixtures.is_empty());
    for fixture in fixtures {
        let size = TermSize {
            cols: fixture.cols,
            rows: fixture.rows,
            ..SIZE
        };
        let (terminal, _rx) = setup(size, 0);
        terminal.feed(fixture.input);
        match fixture.selection {
            Some(((start_col, start_row), (end_col, end_row))) => {
                terminal.select_start(SelectionKind::Simple, start_col, start_row, Side::Left);
                terminal.select_update(end_col, end_row, Side::Right);
            }
            None => terminal.scroll_to_bottom(),
        }
        let frame = terminal.acquire().unwrap();
        check(&frame);
        let header = frame.header();
        assert_eq!((header.cols, header.rows), (fixture.cols, fixture.rows), "{}", fixture.name);
        for expect in fixture.expect_cells {
            let cell = &frame.cells()[usize::from(expect.row) * usize::from(fixture.cols) + usize::from(expect.col)];
            assert_eq!(
                (char::from_u32(cell.ch).unwrap(), zerowidth(&frame, cell), cell.fg, cell.bg, cell.flags),
                (expect.ch, expect.zerowidth, expect.fg, expect.bg, expect.flags),
                "{} at ({}, {})",
                fixture.name,
                expect.col,
                expect.row
            );
        }
        assert_eq!(
            (header.cursor.col, header.cursor.row, header.cursor.shape),
            fixture.expect_cursor,
            "{}",
            fixture.name
        );
    }
}
