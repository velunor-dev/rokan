//! Immutable terminal viewport frames shared with C. FrameHeader must remain first so its
//! address identifies the owning Frame. Raw pointers refer to owned heap buffers stable across
//! moves. Send and Sync rely on immutability after publication. Reuse buffers only after
//! Arc::try_unwrap proves exclusive ownership.
//!
//! Colors are resolved the way Alacritty's `RenderableCell::new` does
//! (`alacritty-0.17.0/src/display/content.rs`, git commit
//! `94e7c8874e526b1e67b349d9ba30ddf81669119e`, `compute_fg_rgb`, `compute_bg_rgb`) with
//! `draw_bold_text_with_bright_colors` off: remote overrides (OSC 4/10/11/12) first, then the
//! palette. Compare resolved rows because upstream damage misses a cleared leading wide spacer
//! in the previous row. Mark both cells of a wide glyph. Focus implies a match even if a
//! backwards search chose a different overlap.

use std::mem;

use crate::event::EventListener;
use crate::grid::Dimensions;
use crate::index::{Column, Line, Point};
use crate::palette::{DIM_FACTOR, Palette};
use crate::term::cell::{Flags, Hyperlink};
use crate::term::color::{COUNT, Colors};
use crate::term::search::Match;
use crate::term::{Term, TermMode};
use crate::vte::ansi::{Color, CursorShape, NamedColor, Rgb};

pub const FRAME_LAYOUT_VERSION: u32 = 1;

pub const BOLD: u32 = 1 << 0;
pub const ITALIC: u32 = 1 << 1;
pub const UNDERLINE: u32 = 1 << 2;
pub const DOUBLE_UNDERLINE: u32 = 1 << 3;
pub const UNDERCURL: u32 = 1 << 4;
pub const DOTTED_UNDERLINE: u32 = 1 << 5;
pub const DASHED_UNDERLINE: u32 = 1 << 6;
pub const STRIKEOUT: u32 = 1 << 7;
pub const DIM: u32 = 1 << 8;
pub const HIDDEN: u32 = 1 << 9;
pub const WIDE: u32 = 1 << 10;
pub const WIDE_SPACER: u32 = 1 << 11;
pub const LEADING_WIDE_SPACER: u32 = 1 << 12;
pub const SELECTED: u32 = 1 << 13;
pub const SEARCH_MATCH: u32 = 1 << 14;
pub const SEARCH_FOCUSED: u32 = 1 << 15;
pub const HYPERLINK: u32 = 1 << 16;

pub const ALT_SCREEN: u32 = 1 << 0;
pub const MOUSE_REPORTING: u32 = 1 << 1;
pub const BRACKETED_PASTE: u32 = 1 << 2;
pub const FOCUS_REPORTING: u32 = 1 << 3;
pub const APP_CURSOR: u32 = 1 << 4;

const FOLLOW_FOREGROUND: u32 = 0xFFFF_FFFF;

const MARKS: u32 = SELECTED | SEARCH_MATCH | SEARCH_FOCUSED;

const CELL_FLAGS: [(Flags, u32); 13] = [
    (Flags::BOLD, BOLD),
    (Flags::ITALIC, ITALIC),
    (Flags::UNDERLINE, UNDERLINE),
    (Flags::DOUBLE_UNDERLINE, DOUBLE_UNDERLINE),
    (Flags::UNDERCURL, UNDERCURL),
    (Flags::DOTTED_UNDERLINE, DOTTED_UNDERLINE),
    (Flags::DASHED_UNDERLINE, DASHED_UNDERLINE),
    (Flags::STRIKEOUT, STRIKEOUT),
    (Flags::DIM, DIM),
    (Flags::HIDDEN, HIDDEN),
    (Flags::WIDE_CHAR, WIDE),
    (Flags::WIDE_CHAR_SPACER, WIDE_SPACER),
    (Flags::LEADING_WIDE_CHAR_SPACER, LEADING_WIDE_SPACER),
];

const MODES: [(TermMode, u32); 5] = [
    (TermMode::ALT_SCREEN, ALT_SCREEN),
    (TermMode::MOUSE_MODE, MOUSE_REPORTING),
    (TermMode::BRACKETED_PASTE, BRACKETED_PASTE),
    (TermMode::FOCUS_IN_OUT, FOCUS_REPORTING),
    (TermMode::APP_CURSOR, APP_CURSOR),
];

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: u32,
    pub fg: u32,
    pub bg: u32,
    pub flags: u32,
    pub extra: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellExtra {
    pub zerowidth_offset: u32,
    pub zerowidth_len: u32,
    pub link: u32,
    pub underline_color: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    pub uri_offset: u32,
    pub uri_len: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: u16,
    pub row: u16,
    pub shape: u8,
    pub blinking: u8,
}

#[repr(C)]
#[derive(Debug)]
pub struct FrameHeader {
    pub layout_version: u32,
    pub cols: u16,
    pub rows: u16,
    pub generation: u64,
    pub row_generations: *const u64,
    pub cells: *const Cell,
    pub extras: *const CellExtra,
    pub extras_len: u32,
    pub links: *const Link,
    pub links_len: u32,
    pub strings: *const u8,
    pub strings_len: u32,
    pub cursor: Cursor,
    pub mode: u32,
    pub display_offset: u32,
    pub history_size: u32,
    pub background: u32,
    pub cursor_color: u32,
}

#[repr(C)]
#[derive(Debug)]
pub struct Frame {
    header: FrameHeader,
    row_generations: Vec<u64>,
    pub(crate) cells: Vec<Cell>,
    extras: Vec<CellExtra>,
    links: Vec<Link>,
    strings: Vec<u8>,
}

unsafe impl Send for Frame {}
unsafe impl Sync for Frame {}

struct Resolver {
    table: [Rgb; COUNT],
}

impl Resolver {
    fn new(overrides: &Colors, palette: &Palette) -> Resolver {
        Resolver {
            table: std::array::from_fn(|index| overrides[index].unwrap_or_else(|| palette.color(index))),
        }
    }

    fn index(&self, index: usize) -> Rgb {
        self.table[index]
    }

    fn fg(&self, color: Color, flags: Flags) -> Rgb {
        let dim_only = flags & Flags::DIM_BOLD == Flags::DIM;
        match color {
            Color::Spec(rgb) if flags.contains(Flags::DIM) => rgb * DIM_FACTOR,
            Color::Spec(rgb) => rgb,
            Color::Named(name) if flags.contains(Flags::DIM) => self.index(name.to_dim() as usize),
            Color::Named(name) => self.index(name as usize),
            Color::Indexed(index @ 0..8) if dim_only => self.index(NamedColor::DimBlack as usize + usize::from(index)),
            Color::Indexed(index @ 8..16) if dim_only => self.index(usize::from(index) - 8),
            Color::Indexed(index) => self.index(index.into()),
        }
    }

    fn bg(&self, color: Color) -> Rgb {
        match color {
            Color::Spec(rgb) => rgb,
            Color::Named(name) => self.index(name as usize),
            Color::Indexed(index) => self.index(index.into()),
        }
    }
}

fn pack(color: Rgb) -> u32 {
    (u32::from(color.r) << 16) | (u32::from(color.g) << 8) | u32::from(color.b)
}

fn mark(cells: &mut [Cell], cols: usize, display_offset: usize, start: Point, end: Point, block: bool, bit: u32) {
    let row = |point: Point| point.line.0 + display_offset as i32;
    let rows = (cells.len() / cols) as i32;
    for viewport_row in row(start).max(0)..=row(end).min(rows - 1) {
        let from = if block || viewport_row == row(start) { start.column.0 } else { 0 };
        let to = if block || viewport_row == row(end) { end.column.0 } else { cols - 1 };
        let line = &mut cells[viewport_row as usize * cols..][..cols];
        for cell in line.iter_mut().take(to + 1).skip(from) {
            cell.flags |= bit;
        }
    }
}

fn bits<F: bitflags::Flags + Copy>(flags: F, table: &[(F, u32)]) -> u32 {
    table.iter().filter(|(flag, _)| flags.intersects(*flag)).fold(0, |acc, (_, bit)| acc | bit)
}

impl Frame {
    pub fn header(&self) -> &FrameHeader {
        &self.header
    }

    pub fn row_generations(&self) -> &[u64] {
        &self.row_generations
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    pub fn extras(&self) -> &[CellExtra] {
        &self.extras
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    pub fn strings(&self) -> &[u8] {
        &self.strings
    }

    pub(crate) fn new<T: EventListener>(term: &Term<T>, palette: &Palette, matches: &[Match], focused: Option<&Match>, spare: Option<Frame>) -> Frame {
        let colors = Resolver::new(term.colors(), palette);
        let (cols, rows) = (term.columns(), term.screen_lines());
        let display_offset = term.grid().display_offset();
        let (mut row_generations, mut cells, mut extras, mut links, mut strings) = spare.map_or_else(Default::default, |spare| {
            (spare.row_generations, spare.cells, spare.extras, spare.links, spare.strings)
        });
        row_generations.clear();
        cells.clear();
        extras.clear();
        links.clear();
        strings.clear();
        cells.reserve(cols * rows);
        let mut last_link: Option<Hyperlink> = None;
        let (mut last_flags, mut last_bits) = (Flags::empty(), 0);
        for row in 0..rows {
            let line = &term.grid()[Line(row as i32 - display_offset as i32)];
            for col in 0..cols {
                let cell = &line[Column(col)];
                let mut fg = colors.fg(cell.fg, cell.flags);
                let mut bg = colors.bg(cell.bg);
                if cell.flags.contains(Flags::INVERSE) {
                    mem::swap(&mut fg, &mut bg);
                }
                if cell.flags.contains(Flags::HIDDEN) {
                    fg = bg;
                }
                if cell.flags != last_flags {
                    (last_flags, last_bits) = (cell.flags, bits(cell.flags, &CELL_FLAGS));
                }
                let mut flags = last_bits;
                let mut extra = 0;
                let link = cell.hyperlink();
                let zerowidth = cell.zerowidth().unwrap_or_default();
                let underline = cell.underline_color();
                if link.is_some() {
                    flags |= HYPERLINK;
                }
                if link.is_some() || underline.is_some() || !zerowidth.is_empty() {
                    let zerowidth_offset = strings.len() as u32;
                    for c in zerowidth {
                        strings.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                    }
                    let zerowidth_len = strings.len() as u32 - zerowidth_offset;
                    let link = link.map_or(0, |link| {
                        if last_link.as_ref() != Some(&link) {
                            let uri_offset = strings.len() as u32;
                            strings.extend_from_slice(link.uri().as_bytes());
                            links.push(Link {
                                uri_offset,
                                uri_len: link.uri().len() as u32,
                            });
                            last_link = Some(link);
                        }
                        links.len() as u32
                    });
                    extras.push(CellExtra {
                        zerowidth_offset,
                        zerowidth_len,
                        link,
                        underline_color: underline.map_or(FOLLOW_FOREGROUND, |color| pack(colors.fg(color, cell.flags))),
                    });
                    extra = extras.len() as u32;
                }
                cells.push(Cell {
                    ch: cell.c.into(),
                    fg: pack(fg),
                    bg: pack(bg),
                    flags,
                    extra,
                });
            }
        }

        let selection = term.selection.as_ref().and_then(|selection| selection.to_range(term));
        if let Some(range) = selection {
            mark(&mut cells, cols, display_offset, range.start, range.end, range.is_block, SELECTED);
        }
        for found in matches {
            mark(&mut cells, cols, display_offset, *found.start(), *found.end(), false, SEARCH_MATCH);
        }
        if let Some(found) = focused {
            mark(
                &mut cells,
                cols,
                display_offset,
                *found.start(),
                *found.end(),
                false,
                SEARCH_MATCH | SEARCH_FOCUSED,
            );
        }
        if selection.is_some() || !matches.is_empty() || focused.is_some() {
            for line in cells.chunks_exact_mut(cols) {
                for col in 0..cols - 1 {
                    if line[col].flags & WIDE != 0 {
                        let both = (line[col].flags | line[col + 1].flags) & MARKS;
                        line[col].flags |= both;
                        line[col + 1].flags |= both;
                    }
                }
            }
        }

        let style = term.cursor_style();
        let cursor = term.renderable_content().cursor;
        let cursor_row = cursor.point.line.0 + display_offset as i32;
        let shape = match cursor.shape {
            CursorShape::Hidden => 0,
            CursorShape::Block => 1,
            CursorShape::Underline => 2,
            CursorShape::Beam => 3,
            CursorShape::HollowBlock => 4,
        };
        let (col, row, shape) = if shape != 0 && (0..rows as i32).contains(&cursor_row) {
            (cursor.point.column.0 as u16, cursor_row as u16, shape)
        } else {
            (0, 0, 0)
        };
        row_generations.resize(rows, 1);
        Frame {
            header: FrameHeader {
                layout_version: FRAME_LAYOUT_VERSION,
                cols: cols as u16,
                rows: rows as u16,
                generation: 1,
                row_generations: row_generations.as_ptr(),
                cells: cells.as_ptr(),
                extras: extras.as_ptr(),
                extras_len: extras.len() as u32,
                links: links.as_ptr(),
                links_len: links.len() as u32,
                strings: strings.as_ptr(),
                strings_len: strings.len() as u32,
                cursor: Cursor {
                    col,
                    row,
                    shape,
                    blinking: style.blinking.into(),
                },
                mode: bits(*term.mode(), &MODES),
                display_offset: display_offset as u32,
                history_size: term.history_size() as u32,
                background: pack(colors.index(NamedColor::Background as usize)),
                cursor_color: pack(colors.index(NamedColor::Cursor as usize)),
            },
            row_generations,
            cells,
            extras,
            links,
            strings,
        }
    }

    pub(crate) fn next<T: EventListener>(
        &self,
        term: &Term<T>,
        palette: &Palette,
        matches: &[Match],
        focused: Option<&Match>,
        spare: &mut Option<Frame>,
    ) -> Option<Frame> {
        let mut frame = Frame::new(term, palette, matches, focused, spare.take());
        let (old, new) = (&self.header, &frame.header);
        let generation = old.generation + 1;
        let resized = (old.cols, old.rows) != (new.cols, new.rows);
        let cursor_changed = (old.cursor, old.cursor_color) != (new.cursor, new.cursor_color);
        let cursor_rows = [old.cursor, new.cursor].map(|cursor| (cursor.shape != 0).then_some(cursor.row));
        let header_changed = cursor_changed
            || (old.mode, old.display_offset, old.history_size, old.background) != (new.mode, new.display_offset, new.history_size, new.background);
        let mut rows_changed = false;
        for row in 0..usize::from(new.rows) {
            let changed = resized || (cursor_changed && cursor_rows.contains(&Some(row as u16))) || !frame.row_eq(self, row);
            frame.row_generations[row] = if changed { generation } else { self.row_generations[row] };
            rows_changed |= changed;
        }
        if !rows_changed && !header_changed {
            *spare = Some(frame);
            return None;
        }
        frame.header.generation = generation;
        Some(frame)
    }

    fn row_eq(&self, other: &Frame, row: usize) -> bool {
        let cols = usize::from(self.header.cols);
        let range = row * cols..(row + 1) * cols;
        self.cells[range.clone()]
            .iter()
            .zip(&other.cells[range])
            .all(|(a, b)| (a.ch, a.fg, a.bg, a.flags) == (b.ch, b.fg, b.bg, b.flags) && self.extra_content(a) == other.extra_content(b))
    }

    fn extra_content(&self, cell: &Cell) -> (&[u8], Option<&[u8]>, u32) {
        let Some(index) = cell.extra.checked_sub(1) else {
            return (&[], None, FOLLOW_FOREGROUND);
        };
        let extra = self.extras[index as usize];
        let uri = extra.link.checked_sub(1).map(|index| {
            let link = self.links[index as usize];
            self.string(link.uri_offset, link.uri_len)
        });
        (self.string(extra.zerowidth_offset, extra.zerowidth_len), uri, extra.underline_color)
    }

    fn string(&self, offset: u32, len: u32) -> &[u8] {
        &self.strings[offset as usize..][..len as usize]
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};
    use std::sync::{Arc, Barrier, Mutex, OnceLock, Weak};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::grid::Scroll;
    use crate::palette::Palette;
    use crate::session::{OutboundRx, PUBLISH_INTERVAL, TermEvent, TermSize, Terminal, outbound_channel};
    use crate::vte::ansi::Rgb;

    const SIZE: TermSize = TermSize {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };

    type Events = Arc<Mutex<Vec<TermEvent>>>;

    fn setup(size: TermSize) -> (Arc<Terminal>, OutboundRx, Events) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let (tx, rx) = outbound_channel(64);
        let terminal = Terminal::new(size, Palette::default(), 100, tx, Box::new(move |event| sink.lock().unwrap().push(event)));
        (terminal, rx, events)
    }

    fn wait_for(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(5), "condition not reached within 5 s");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn flushed(terminal: &Terminal) {
        wait_for(|| terminal.inner.lock().deadline().is_none());
    }

    fn settle(terminal: &Terminal) -> Arc<Frame> {
        flushed(terminal);
        terminal.acquire().unwrap()
    }

    fn cell(frame: &Frame, col: usize, row: usize) -> &Cell {
        &frame.cells[row * usize::from(frame.header.cols) + col]
    }

    fn extra<'a>(frame: &'a Frame, cell: &Cell) -> &'a CellExtra {
        &frame.extras[cell.extra as usize - 1]
    }

    fn text(frame: &Frame, offset: u32, len: u32) -> &str {
        std::str::from_utf8(frame.string(offset, len)).unwrap()
    }

    fn wakeups(events: &Events) -> usize {
        events.lock().unwrap().iter().filter(|event| **event == TermEvent::Wakeup).count()
    }

    #[test]
    fn frame_layout_is_pinned() {
        assert_eq!(
            [
                size_of::<Cell>(),
                size_of::<CellExtra>(),
                size_of::<Link>(),
                size_of::<Cursor>(),
                size_of::<FrameHeader>()
            ],
            [20, 16, 8, 6, 104]
        );
        assert_eq!(
            [
                offset_of!(Cell, ch),
                offset_of!(Cell, fg),
                offset_of!(Cell, bg),
                offset_of!(Cell, flags),
                offset_of!(Cell, extra)
            ],
            [0, 4, 8, 12, 16]
        );
        assert_eq!(
            [
                offset_of!(CellExtra, zerowidth_offset),
                offset_of!(CellExtra, zerowidth_len),
                offset_of!(CellExtra, link),
                offset_of!(CellExtra, underline_color)
            ],
            [0, 4, 8, 12]
        );
        assert_eq!([offset_of!(Link, uri_offset), offset_of!(Link, uri_len)], [0, 4]);
        assert_eq!(
            [
                offset_of!(Cursor, col),
                offset_of!(Cursor, row),
                offset_of!(Cursor, shape),
                offset_of!(Cursor, blinking)
            ],
            [0, 2, 4, 5]
        );
        assert_eq!(
            [
                offset_of!(FrameHeader, layout_version),
                offset_of!(FrameHeader, cols),
                offset_of!(FrameHeader, rows),
                offset_of!(FrameHeader, generation),
                offset_of!(FrameHeader, row_generations),
                offset_of!(FrameHeader, cells),
                offset_of!(FrameHeader, extras),
                offset_of!(FrameHeader, extras_len),
                offset_of!(FrameHeader, links),
                offset_of!(FrameHeader, links_len),
                offset_of!(FrameHeader, strings),
                offset_of!(FrameHeader, strings_len),
                offset_of!(FrameHeader, cursor),
                offset_of!(FrameHeader, mode),
                offset_of!(FrameHeader, display_offset),
                offset_of!(FrameHeader, history_size),
                offset_of!(FrameHeader, background),
                offset_of!(FrameHeader, cursor_color),
            ],
            [0, 4, 6, 8, 16, 24, 32, 40, 48, 56, 64, 72, 76, 84, 88, 92, 96, 100]
        );
        assert_eq!(offset_of!(Frame, header), 0);
        assert_eq!(FRAME_LAYOUT_VERSION, 1);
    }

    #[test]
    fn frame_first_frame_exists() {
        let (terminal, _rx, _events) = setup(SIZE);
        let frame = terminal.acquire().unwrap();
        let header = frame.header();
        assert_eq!((header.layout_version, header.cols, header.rows, header.generation), (1, 80, 24, 1));
        assert_eq!(frame.row_generations, [1; 24]);
        assert_eq!(frame.cells.len(), 80 * 24);
        assert!(frame.cells.iter().all(|cell| cell.ch == u32::from(' ') && cell.extra == 0));
    }

    #[test]
    fn frame_unchanged_reuses_frame() {
        let (terminal, _rx, _events) = setup(SIZE);
        let first = terminal.acquire().unwrap();
        assert!(Arc::ptr_eq(&first, &terminal.acquire().unwrap()));
        terminal.feed(b"");
        assert!(Arc::ptr_eq(&first, &settle(&terminal)));
    }

    #[test]
    fn frame_row_generations_follow_content() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"\x1b[5;1Hx");
        let frame = settle(&terminal);
        assert_eq!(frame.header.generation, 2);
        let expected: Vec<u64> = (0..24).map(|row| if row == 0 || row == 4 { 2 } else { 1 }).collect();
        assert_eq!(frame.row_generations, expected);
    }

    #[test]
    fn frame_resize_bumps_all_rows() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.resize(TermSize { cols: 100, ..SIZE });
        let frame = terminal.acquire().unwrap();
        assert_eq!((frame.header.cols, frame.header.generation), (100, 2));
        assert!(frame.row_generations.iter().all(|&generation| generation == 2));
    }

    #[test]
    fn frame_held_frame_not_reused() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"x");
        let held = settle(&terminal);
        for byte in [b"\ry", b"\rz"] {
            terminal.feed(byte);
            flushed(&terminal);
        }
        assert_eq!(cell(&held, 0, 0).ch, u32::from('x'));
        assert_eq!(cell(&terminal.acquire().unwrap(), 0, 0).ch, u32::from('z'));
    }

    #[test]
    fn frame_header_only_change_publishes() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"\x1b[?2004h");
        let frame = settle(&terminal);
        assert_eq!(frame.header.generation, 2);
        assert_ne!(frame.header.mode & BRACKETED_PASTE, 0);
        assert_eq!(frame.row_generations, [1; 24]);
    }

    #[test]
    fn frame_wakeup_once_per_acquire() {
        let (terminal, _rx, events) = setup(SIZE);
        terminal.acquire();
        for byte in [b"a", b"b", b"c"] {
            terminal.feed(byte);
            flushed(&terminal);
        }
        wait_for(|| wakeups(&events) >= 1);
        let frame = terminal.acquire().unwrap();
        assert_eq!(frame.header.generation, 4);
        assert_eq!(wakeups(&events), 1);
        terminal.feed(b"d");
        wait_for(|| wakeups(&events) >= 2);
        flushed(&terminal);
        assert_eq!(wakeups(&events), 2);
        terminal.acquire();
        terminal.feed(b"\x1b[?2026hX");
        wait_for(|| wakeups(&events) >= 3);
        flushed(&terminal);
        assert_eq!(wakeups(&events), 3);
        assert_eq!(cell(&terminal.acquire().unwrap(), 4, 0).ch, u32::from('X'));
    }

    #[test]
    fn frame_stale_wake_does_not_swallow_next() {
        let events: Events = Arc::default();
        let slot: Arc<OnceLock<Weak<Terminal>>> = Arc::default();
        let (sink, inner) = (events.clone(), slot.clone());
        let callback = move |event: TermEvent| {
            if event == TermEvent::Bell
                && let Some(terminal) = inner.get().and_then(Weak::upgrade)
            {
                terminal.acquire();
            }
            sink.lock().unwrap().push(event);
        };
        let (tx, _rx) = outbound_channel(64);
        let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, Box::new(callback));
        slot.set(Arc::downgrade(&terminal)).unwrap();
        thread::sleep(PUBLISH_INTERVAL);
        terminal.feed(b"x\x07");
        assert_eq!(*events.lock().unwrap(), [TermEvent::Bell]);
        events.lock().unwrap().clear();
        thread::sleep(PUBLISH_INTERVAL);
        terminal.feed(b"y");
        assert_eq!(*events.lock().unwrap(), [TermEvent::Wakeup]);
    }

    #[test]
    fn frame_publish_throttled() {
        let (terminal, _rx, _events) = setup(SIZE);
        let start = terminal.acquire().unwrap().header.generation;
        let began = Instant::now();
        for i in 0..1000u32 {
            terminal.feed(&[b'0' + (i % 10) as u8]);
        }
        let ended = Instant::now();
        let deadline = terminal.inner.lock().deadline();
        assert!(deadline.is_none_or(|deadline| deadline <= ended + PUBLISH_INTERVAL));
        wait_for(|| cell(&terminal.acquire().unwrap(), 39, 12).ch == u32::from('9'));
        let published = terminal.acquire().unwrap().header.generation - start;
        let window = ended - began;
        let allowed = (window.as_micros() / PUBLISH_INTERVAL.as_micros()) as u64 + 2;
        assert!(published <= allowed, "{published} publishes in {window:?}, allowed {allowed}");
    }

    #[test]
    fn frame_wide_overwrite_marks_previous_row() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed("\x1b[1;80H中".as_bytes());
        let before = settle(&terminal);
        assert_ne!(cell(&before, 79, 0).flags & LEADING_WIDE_SPACER, 0);
        assert_ne!(cell(&before, 0, 1).flags & WIDE, 0);
        terminal.feed(b"\x1b[2;1Ha");
        let after = settle(&terminal);
        let generation = after.header.generation;
        assert_eq!((after.row_generations[0], after.row_generations[1]), (generation, generation));
        assert_eq!(cell(&after, 79, 0).flags & LEADING_WIDE_SPACER, 0);
    }

    #[test]
    fn frame_palette_change_bumps_rows() {
        let (terminal, _rx, _events) = setup(SIZE);
        let foreground = Rgb { r: 1, g: 2, b: 3 };
        terminal.set_palette(Palette {
            foreground,
            ..Palette::default()
        });
        let frame = terminal.acquire().unwrap();
        assert_eq!(frame.header.generation, 2);
        assert!(frame.row_generations.iter().all(|&generation| generation == 2));
        assert_eq!(cell(&frame, 0, 0).fg, 0x010203);
    }

    #[test]
    fn frame_colors_resolved() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"\x1b[38;2;1;2;3m\x1b[48;5;196mX\x1b[0m\x1b[7mY");
        let frame = settle(&terminal);
        assert_eq!((cell(&frame, 0, 0).fg, cell(&frame, 0, 0).bg), (0x010203, 0xff0000));
        assert_eq!((cell(&frame, 1, 0).fg, cell(&frame, 1, 0).bg), (0x181818, 0xd8d8d8));
        assert_eq!((frame.header.background, frame.header.cursor_color), (0x181818, 0xd8d8d8));
    }

    #[test]
    fn frame_wide_combining_zwj() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed("中e\u{301}👩\u{200d}💻".as_bytes());
        let frame = settle(&terminal);
        let zerowidth = |col| {
            let extra = extra(&frame, cell(&frame, col, 0));
            text(&frame, extra.zerowidth_offset, extra.zerowidth_len)
        };
        assert_eq!((cell(&frame, 0, 0).ch, cell(&frame, 0, 0).flags), (u32::from('中'), WIDE));
        assert_eq!(cell(&frame, 1, 0).flags, WIDE_SPACER);
        assert_eq!(cell(&frame, 2, 0).ch, u32::from('e'));
        assert_eq!(zerowidth(2), "\u{301}");
        assert_eq!((cell(&frame, 3, 0).ch, cell(&frame, 3, 0).flags), (u32::from('👩'), WIDE));
        assert_eq!(zerowidth(3), "\u{200d}");
        assert_eq!(cell(&frame, 4, 0).flags, WIDE_SPACER);
        assert_eq!((cell(&frame, 5, 0).ch, cell(&frame, 5, 0).flags), (u32::from('💻'), WIDE));
        assert_eq!(cell(&frame, 6, 0).flags, WIDE_SPACER);
        assert_eq!(cell(&frame, 7, 0).ch, u32::from(' '));
        assert_eq!(frame.extras.len(), 2);
        assert_eq!(frame.header.cursor.col, 7);
    }

    #[test]
    fn frame_tiny_terminal_wide_char() {
        let (terminal, _rx, _events) = setup(TermSize { cols: 2, rows: 1, ..SIZE });
        terminal.feed("中🙂".as_bytes());
        let frame = settle(&terminal);
        let header = frame.header();
        assert_eq!((header.cols, header.rows, frame.cells.len(), frame.row_generations.len()), (2, 1, 2, 1));
        assert!(frame.cells.iter().all(|cell| cell.extra as usize <= frame.extras.len()));
        assert!(
            frame
                .extras
                .iter()
                .all(|extra| { (extra.zerowidth_offset + extra.zerowidth_len) as usize <= frame.strings.len() && extra.link as usize <= frame.links.len() })
        );
        assert!(header.cursor.col < 2 && header.cursor.row < 1);
        assert_eq!(header.extras_len as usize, frame.extras.len());
        assert_eq!(header.strings_len as usize, frame.strings.len());
    }

    #[test]
    fn frame_hyperlink_in_extra() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"\x1b]8;;https://a.example\x1b\\L\x1b]8;;\x1b\\");
        let frame = settle(&terminal);
        let link_cell = cell(&frame, 0, 0);
        assert_eq!(link_cell.ch, u32::from('L'));
        assert_ne!(link_cell.flags & HYPERLINK, 0);
        let link = frame.links[extra(&frame, link_cell).link as usize - 1];
        assert_eq!(text(&frame, link.uri_offset, link.uri_len), "https://a.example");
        assert_eq!((frame.links.len(), frame.header.links_len), (1, 1));
        assert_eq!(extra(&frame, link_cell).underline_color, 0xFFFF_FFFF);
        assert_eq!(cell(&frame, 1, 0).flags & HYPERLINK, 0);
    }

    #[test]
    fn frame_cursor_in_viewport() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"\x1b[3;4H");
        let frame = settle(&terminal);
        assert_eq!(
            frame.header.cursor,
            Cursor {
                col: 3,
                row: 2,
                shape: 1,
                blinking: 0
            }
        );
        terminal.feed(&b"line\r\n".repeat(40));
        {
            let mut inner = terminal.inner.lock();
            inner.term.scroll_display(Scroll::Delta(5));
            terminal.publish(&mut inner);
        }
        let frame = terminal.acquire().unwrap();
        assert_eq!(frame.header.display_offset, 5);
        assert_eq!(frame.header.history_size, 19);
        assert_eq!(frame.header.cursor.shape, 0);
    }

    #[test]
    fn frame_offscreen_cursor_change_keeps_rows() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(&b"line\r\n".repeat(40));
        {
            let mut inner = terminal.inner.lock();
            inner.term.scroll_display(Scroll::Delta(5));
            terminal.publish(&mut inner);
        }
        let before = settle(&terminal);
        assert_eq!(before.header.cursor.shape, 0);
        terminal.feed(b"\x1b]12;rgb:12/34/56\x07");
        let after = settle(&terminal);
        assert_eq!(after.header.generation, before.header.generation + 1);
        assert_eq!(after.header.cursor_color, 0x123456);
        assert_eq!(after.row_generations, before.row_generations);
    }

    #[test]
    fn frame_concurrent_close_hides_frame() {
        for _ in 0..50 {
            let (terminal, _rx, _events) = setup(SIZE);
            let barrier = Arc::new(Barrier::new(4));
            let threads: Vec<_> = (0..4)
                .map(|i| {
                    let (terminal, barrier) = (terminal.clone(), barrier.clone());
                    thread::spawn(move || {
                        barrier.wait();
                        if i % 2 == 0 {
                            terminal.close();
                        } else {
                            while !terminal.is_closed() {
                                std::hint::spin_loop();
                            }
                        }
                        terminal.acquire().is_none()
                    })
                })
                .collect();
            assert!(threads.into_iter().all(|thread| thread.join().unwrap()));
        }
    }

    #[test]
    fn frame_release_after_close_and_across_threads() {
        let (terminal, _rx, _events) = setup(SIZE);
        terminal.feed(b"hi");
        let frame = settle(&terminal);
        terminal.close();
        assert!(terminal.acquire().is_none());
        drop(terminal);
        thread::spawn(move || {
            let header = frame.header();
            let cells = unsafe { std::slice::from_raw_parts(header.cells, usize::from(header.cols) * usize::from(header.rows)) };
            let generations = unsafe { std::slice::from_raw_parts(header.row_generations, usize::from(header.rows)) };
            assert_eq!((cells[0].ch, cells[1].ch, cells[2].ch), (u32::from('h'), u32::from('i'), u32::from(' ')));
            assert_eq!(generations[0], header.generation);
            drop(frame);
        })
        .join()
        .unwrap();
    }
}
