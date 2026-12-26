//! Scrollback, selection, search and links on a Terminal. Check viewport coordinates under the
//! lock used for the change. Only resolve links against the drawn generation with no publish
//! pending or replay in progress since hit testing reads the live grid.
//!
//! Track focus by the active grid's scroll and reset counters. Reject it across screen changes
//! or reflow. Counters miss partial scrolls and overwrites, so recheck the exact match through
//! the logical line end to preserve context for $ (see hint.rs). Compile search patterns
//! outside the terminal lock. Index the first match and cumulative count per matching row
//! for one pattern until the next grid mutation. Both directions use forward non-overlapping
//! matches, so dense searches need space proportional to rows instead of cells.
//!
//! shortcut: without marks every jump scans the whole history under the terminal lock, measure at
//! the largest scrollback and keep an index of marked rows if it is too slow.

use std::fmt;

use parking_lot::MutexGuard;

use crate::grid::{Dimensions, Scroll};
use crate::hint::{self, URL_REGEX};
use crate::index::{Column, Direction, Line, Point, Side as GridSide};
use crate::selection::{Selection, SelectionType};
use crate::session::{Inner, Terminal};
use crate::term::cell::Flags;
use crate::term::search::{Match, RegexIter, RegexSearch};
use crate::term::{Term, TermMode, viewport_to_point};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    Simple,
    Block,
    Semantic,
    Lines,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl From<Side> for GridSide {
    fn from(side: Side) -> Self {
        match side {
            Side::Left => GridSide::Left,
            Side::Right => GridSide::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchError {
    InvalidPattern,
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SearchError::InvalidPattern => "invalid search pattern",
        })
    }
}

impl std::error::Error for SearchError {}

pub(crate) struct Search {
    regex: RegexSearch,
    pub(crate) rows: Option<Vec<(Point, usize)>>,
    position: Option<(usize, usize)>,
    pub(crate) focus: Option<Focus>,
}

pub(crate) struct Focus {
    range: Match,
    scrolled: u64,
    resets: u64,
    alt: bool,
}

impl Focus {
    fn new<T>(term: &Term<T>, range: Match) -> Focus {
        Focus {
            range,
            scrolled: term.grid().scrolled_lines(),
            resets: term.grid().resets(),
            alt: term.mode().contains(TermMode::ALT_SCREEN),
        }
    }
}

impl Search {
    fn focused<T>(&mut self, term: &Term<T>) -> Option<Match> {
        let focus = self.focus.take()?;
        if focus.alt != term.mode().contains(TermMode::ALT_SCREEN) || focus.resets != term.grid().resets() {
            return None;
        }
        let moved = term.grid().scrolled_lines() - focus.scrolled;
        let (start, end) = focus.range.into_inner();
        if i64::from(start.line.0) - (moved as i64) < i64::from(term.topmost_line().0) {
            return None;
        }
        let shift = |point: Point| Point::new(Line(point.line.0 - moved as i32), point.column);
        let range = shift(start)..=shift(end);
        let (_, line_end) = hint::logical_line(term, range.end().line);
        if term.regex_search_right(&mut self.regex, *range.start(), line_end).as_ref() != Some(&range) {
            return None;
        }
        self.focus = Some(Focus::new(term, range.clone()));
        Some(range)
    }

    pub(crate) fn highlights<T>(&mut self, term: &Term<T>) -> (Vec<Match>, Option<Match>) {
        let focused = self.focused(term);
        (hint::visible_matches(term, &mut self.regex), focused)
    }
}

fn viewport_point<T>(term: &Term<T>, col: u16, row: u16) -> Option<Point> {
    let (col, row) = (usize::from(col), usize::from(row));
    (col < term.columns() && row < term.screen_lines()).then(|| viewport_to_point(term.grid().display_offset(), Point::new(row, Column(col))))
}

impl Terminal {
    pub fn scroll_display(&self, lines: i32) {
        self.interact(|inner| inner.term.scroll_display(Scroll::Delta(lines)));
    }

    pub fn scroll_to_bottom(&self) {
        self.interact(|inner| inner.term.scroll_display(Scroll::Bottom));
    }

    pub fn jump_prompt(&self, forward: bool) -> bool {
        self.interact(|inner| {
            let term = &mut inner.term;
            let offset = term.grid().display_offset();
            let top = -(offset as i32);
            let marked = |line: &i32| term.grid()[Line(*line)].stored().iter().any(|cell| cell.flags.contains(Flags::PROMPT));
            let target = if forward {
                (top + 1..0).find(marked)
            } else {
                (term.topmost_line().0..top).rev().find(marked)
            };
            match target {
                Some(line) => term.scroll_display(Scroll::Delta(top - line)),
                None if forward => term.scroll_display(Scroll::Bottom),
                None => {}
            }
            term.grid().display_offset() != offset
        })
    }

    pub fn select_start(&self, kind: SelectionKind, col: u16, row: u16, side: Side) {
        let kind = match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Block => SelectionType::Block,
            SelectionKind::Semantic => SelectionType::Semantic,
            SelectionKind::Lines => SelectionType::Lines,
        };
        self.interact_at(col, row, |inner, point| inner.term.selection = Some(Selection::new(kind, point, side.into())));
    }

    pub fn select_update(&self, col: u16, row: u16, side: Side) {
        self.interact_at(col, row, |inner, point| {
            if let Some(selection) = &mut inner.term.selection {
                selection.update(point, side.into());
            }
        });
    }

    pub fn select_clear(&self) {
        self.interact(|inner| inner.term.selection = None);
    }

    pub fn selection_text(&self) -> Option<String> {
        self.inner.lock().term.selection_to_string()
    }

    pub fn search(&self, pattern: &str) -> Result<(), SearchError> {
        let (search, result) = match (!pattern.is_empty()).then(|| RegexSearch::new(pattern)).transpose() {
            Ok(regex) => (
                regex.map(|regex| Search {
                    regex,
                    focus: None,
                    rows: None,
                    position: None,
                }),
                Ok(()),
            ),
            Err(_) => (None, Err(SearchError::InvalidPattern)),
        };
        self.set_search(search);
        result
    }

    pub fn search_next(&self, forward: bool) -> bool {
        self.interact(|inner| {
            let Inner { term, search, .. } = inner;
            let Some(search) = search else {
                return false;
            };
            let top = Line(-(term.grid().display_offset() as i32));
            let focus = search.focused(term);
            let end = Point::new(term.bottommost_line(), term.last_column());
            let rows = search.rows.get_or_insert_with(|| {
                let start = Point::new(term.topmost_line(), Column(0));
                let mut rows: Vec<(Point, usize)> = Vec::new();
                for (i, found) in RegexIter::new(start, end, Direction::Right, term, &mut search.regex).enumerate() {
                    match rows.last_mut() {
                        Some((first, count)) if first.line == found.start().line => *count = i + 1,
                        _ => rows.push((*found.start(), i + 1)),
                    }
                }
                rows
            });
            let Some(&(_, total)) = rows.last() else { return false };
            let line = focus
                .as_ref()
                .map_or(if forward { top + term.bottommost_line().0 } else { top }, |m| m.start().line);
            let row = rows.partition_point(|(p, _)| p.line < line);
            let mut index = if row == 0 { 0 } else { rows[row - 1].1 };
            if let Some(&(first, count)) = rows.get(row).filter(|(p, _)| p.line == line) {
                if let Some(focus) = focus {
                    index += RegexIter::new(first, end, Direction::Right, term, &mut search.regex)
                        .take(count - index)
                        .take_while(|m| m.start() < focus.start() || (!forward && m.start() == focus.start()))
                        .count();
                } else if forward {
                    index = count;
                }
            }
            index = if forward { (index + total - 1) % total } else { index % total };
            let row = rows.partition_point(|(_, count)| *count <= index);
            let offset = if row == 0 { index } else { index - rows[row - 1].1 };
            let found = RegexIter::new(rows[row].0, end, Direction::Right, term, &mut search.regex).nth(offset);
            search.focus = found.map(|found| {
                term.scroll_to_point(*found.start());
                Focus::new(term, found)
            });
            search.position = search.focus.as_ref().map(|_| (index + 1, total));
            search.focus.is_some()
        })
    }

    pub fn search_position(&self) -> Option<(usize, usize)> {
        let inner = self.inner.lock();
        let search = inner.search.as_ref()?;
        search.rows.as_ref()?;
        search.position
    }

    pub fn search_clear(&self) {
        self.set_search(None);
    }

    pub fn link_at(&self, generation: u64, col: u16, row: u16) -> Option<String> {
        let mut inner = self.inner.lock();
        if !self.shows(&inner, generation) {
            return None;
        }
        let Inner { term, url, .. } = &mut *inner;
        let point = viewport_point(term, col, row)?;
        if let Some(link) = term.grid()[point].hyperlink() {
            return Some(link.uri().to_owned());
        }
        let regex = url.get_or_insert_with(|| RegexSearch::new(URL_REGEX).expect("URL_REGEX compiles"));
        let found = hint::url_at(term, regex, point)?;
        Some(term.bounds_to_string(*found.start(), *found.end()))
    }

    fn set_search(&self, search: Option<Search>) {
        let mut inner = self.inner.lock();
        inner.search = search;
        self.publish_unlocked(inner);
    }

    fn interact<R: Default>(&self, change: impl FnOnce(&mut Inner) -> R) -> R {
        let mut inner = self.inner.lock();
        let result = if inner.replaying { R::default() } else { change(&mut inner) };
        self.publish_unlocked(inner);
        result
    }

    fn interact_at(&self, col: u16, row: u16, change: impl FnOnce(&mut Inner, Point)) {
        let mut inner = self.inner.lock();
        if !inner.replaying
            && let Some(point) = viewport_point(&inner.term, col, row)
        {
            change(&mut inner, point);
            self.publish_unlocked(inner);
        }
    }

    fn publish_unlocked(&self, mut inner: MutexGuard<'_, Inner>) {
        self.publish(&mut inner);
        let actions = inner.actions();
        drop(inner);
        self.dispatch(actions);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::frame::{Frame, SEARCH_FOCUSED, SEARCH_MATCH, SELECTED};
    use crate::palette::Palette;
    use crate::session::{TermSize, Terminal, outbound_channel};

    const SIZE: TermSize = TermSize {
        cols: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };

    fn setup(scrollback: usize) -> Arc<Terminal> {
        let (tx, _rx) = outbound_channel(64);
        Terminal::new(SIZE, Palette::default(), scrollback, tx, Box::new(|_| {}))
    }

    fn settle(terminal: &Terminal) -> Arc<Frame> {
        let start = Instant::now();
        while terminal.inner.lock().deadline().is_some() {
            assert!(start.elapsed() < Duration::from_secs(5), "publish not flushed within 5 s");
            thread::sleep(Duration::from_millis(1));
        }
        terminal.acquire().unwrap()
    }

    fn link(terminal: &Terminal, col: u16, row: u16) -> Option<String> {
        terminal.link_at(settle(terminal).header().generation, col, row)
    }

    fn lines(terminal: &Terminal, range: std::ops::Range<usize>, text: impl Fn(usize) -> String) {
        for i in range {
            terminal.feed(format!("{}\r\n", text(i)).as_bytes());
        }
    }

    fn flagged(frame: &Frame, bit: u32) -> Vec<(usize, usize)> {
        let cols = usize::from(frame.header().cols);
        frame
            .cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.flags & bit != 0)
            .map(|(i, _)| (i % cols, i / cols))
            .collect()
    }

    fn chars(frame: &Frame, cells: &[(usize, usize)]) -> String {
        let cols = usize::from(frame.header().cols);
        cells
            .iter()
            .map(|&(col, row)| char::from_u32(frame.cells[row * cols + col].ch).unwrap())
            .collect()
    }

    fn row(cols: std::ops::Range<usize>, row: usize) -> Vec<(usize, usize)> {
        cols.map(|col| (col, row)).collect()
    }

    #[test]
    fn scrollback_and_back() {
        let terminal = setup(100);
        lines(&terminal, 0..30, |i| format!("line {i}"));
        settle(&terminal);
        terminal.scroll_display(5);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 5);
        terminal.scroll_to_bottom();
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
    }

    #[test]
    fn select_simple_and_copy() {
        let terminal = setup(100);
        terminal.feed(b"hello world");
        terminal.select_start(SelectionKind::Simple, 80, 0, Side::Left);
        assert_eq!(terminal.selection_text(), None);
        terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
        terminal.select_update(4, 0, Side::Right);
        terminal.select_update(0, 24, Side::Right);
        assert_eq!(terminal.selection_text().as_deref(), Some("hello"));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SELECTED), row(0..5, 0));
        terminal.select_clear();
        assert_eq!(terminal.selection_text(), None);
        assert!(flagged(&terminal.acquire().unwrap(), SELECTED).is_empty());
    }

    #[test]
    fn select_in_scrollback() {
        let terminal = setup(100);
        lines(&terminal, 0..30, |i| format!("line {i}"));
        terminal.scroll_display(5);
        terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
        terminal.select_update(5, 0, Side::Right);
        assert_eq!(terminal.selection_text().as_deref(), Some("line 2"));
    }

    #[test]
    fn select_semantic_word() {
        let terminal = setup(100);
        terminal.feed(b"hello world");
        terminal.select_start(SelectionKind::Semantic, 8, 0, Side::Left);
        assert_eq!(terminal.selection_text().as_deref(), Some("world"));
    }

    #[test]
    fn select_wide_char() {
        let terminal = setup(100);
        terminal.feed("中".as_bytes());
        terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
        terminal.select_update(0, 0, Side::Right);
        assert_eq!(terminal.selection_text().as_deref(), Some("中"));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SELECTED), row(0..2, 0));
    }

    #[test]
    fn search_marks_and_moves() {
        let terminal = setup(100);
        terminal.feed(b"foo bar\r\nbaz foo");
        assert_eq!(terminal.search("foo"), Ok(()));
        let frame = terminal.acquire().unwrap();
        assert_eq!(flagged(&frame, SEARCH_MATCH), [row(0..3, 0), row(4..7, 1)].concat());
        assert!(flagged(&frame, SEARCH_FOCUSED).is_empty());
        assert!(terminal.search_next(true));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED), row(4..7, 1));
        assert!(terminal.search_next(true));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED), row(0..3, 0));
        assert_eq!(terminal.search("("), Err(SearchError::InvalidPattern));
        let frame = terminal.acquire().unwrap();
        assert!(flagged(&frame, SEARCH_MATCH).is_empty());
        assert!(flagged(&frame, SEARCH_FOCUSED).is_empty());
        assert!(!terminal.search_next(true));
        terminal.search("nothing").unwrap();
        assert!(!terminal.search_next(false));
    }

    #[test]
    fn search_wraps() {
        let terminal = setup(100);
        terminal.feed(b"x foo");
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        let first = flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED);
        assert_eq!(first, row(2..5, 0));
        assert!(terminal.search_next(true));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED), first);
        terminal.search_clear();
        assert!(flagged(&terminal.acquire().unwrap(), SEARCH_MATCH).is_empty());
    }

    #[test]
    fn search_next_scrolls_to_match() {
        let terminal = setup(100);
        lines(&terminal, 0..40, |i| if i == 2 { "foo".into() } else { format!("l{i}") });
        settle(&terminal);
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        let frame = terminal.acquire().unwrap();
        assert!(frame.header().display_offset > 0);
        assert_eq!(chars(&frame, &flagged(&frame, SEARCH_FOCUSED)), "foo");
    }

    #[test]
    fn focus_follows_output_at_scrollback_limit() {
        let terminal = setup(10);
        lines(&terminal, 0..40, |i| if i == 20 { "foo".into() } else { format!("l{i}") });
        assert_eq!(settle(&terminal).header().history_size, 10);
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED), row(0..3, 3));
        lines(&terminal, 0..3, |i| format!("a{i}"));
        let frame = settle(&terminal);
        let focused = flagged(&frame, SEARCH_FOCUSED);
        assert_eq!(focused, row(0..3, 0));
        assert_eq!(chars(&frame, &focused), "foo");
        lines(&terminal, 0..10, |i| format!("b{i}"));
        settle(&terminal);
        terminal.scroll_display(10);
        let frame = terminal.acquire().unwrap();
        assert_eq!(chars(&frame, &flagged(&frame, SEARCH_FOCUSED)), "foo");
        terminal.scroll_to_bottom();
        lines(&terminal, 0..1, |i| format!("c{i}"));
        settle(&terminal);
        terminal.scroll_display(10);
        assert!(flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED).is_empty());
        assert!(terminal.inner.lock().search.as_ref().unwrap().focus.is_none());
    }

    #[test]
    fn resize_clears_focus() {
        let terminal = setup(100);
        terminal.feed(b"foo");
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        terminal.resize(TermSize { cols: 60, ..SIZE });
        let frame = terminal.acquire().unwrap();
        assert!(flagged(&frame, SEARCH_FOCUSED).is_empty());
        assert_eq!(flagged(&frame, SEARCH_MATCH), row(0..3, 0));
    }

    #[test]
    fn link_from_text_and_osc8() {
        let terminal = setup(100);
        terminal.feed(b"see https://example.com/a?b=1 end\r\n(https://example.com/x).\r\n\x1b]8;;https://osc.example/\x07link\x1b]8;;\x07");
        assert_eq!(link(&terminal, 10, 0).as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(link(&terminal, 31, 0), None);
        assert_eq!(link(&terminal, 5, 1).as_deref(), Some("https://example.com/x"));
        assert_eq!(link(&terminal, 22, 1), None);
        assert_eq!(link(&terminal, 1, 2).as_deref(), Some("https://osc.example/"));
        assert_eq!(link(&terminal, 80, 0), None);
    }

    #[test]
    fn link_across_soft_wrap() {
        let terminal = setup(100);
        terminal.resize(TermSize { cols: 20, ..SIZE });
        terminal.feed(b"go https://example.com/long/path ok");
        assert_eq!(link(&terminal, 2, 1).as_deref(), Some("https://example.com/long/path"));
    }
    #[test]
    fn scroll_display_extremes_saturate() {
        let terminal = setup(100);
        lines(&terminal, 0..30, |i| format!("line {i}"));
        settle(&terminal);
        terminal.scroll_display(2);
        terminal.scroll_display(i32::MAX);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 7);
        terminal.scroll_display(i32::MIN);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
        terminal.scroll_display(3);
        terminal.scroll_display(i32::MIN);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
    }

    #[test]
    fn stale_focus_is_dropped() {
        let terminal = setup(100);
        terminal.feed(b"foo");
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        terminal.feed(b"\rbar");
        assert!(flagged(&settle(&terminal), SEARCH_FOCUSED).is_empty());
        assert!(!terminal.search_next(true));
        assert!(terminal.inner.lock().search.as_ref().unwrap().focus.is_none());

        terminal.feed(b"\rfoo");
        assert!(terminal.search_next(true));
        terminal.feed(b"\x1bc");
        assert!(flagged(&settle(&terminal), SEARCH_FOCUSED).is_empty());
        assert!(terminal.inner.lock().search.as_ref().unwrap().focus.is_none());
    }

    #[test]
    fn focus_dropped_when_line_wraps_past_anchor() {
        let terminal = setup(100);
        terminal.resize(TermSize { cols: 20, ..SIZE });
        terminal.feed(format!("{}foo", "x".repeat(17)).as_bytes());
        terminal.search("foo$").unwrap();
        assert!(terminal.search_next(false));
        assert_eq!(flagged(&terminal.acquire().unwrap(), SEARCH_FOCUSED), row(17..20, 0));
        terminal.feed(b"bar");
        let frame = settle(&terminal);
        assert!(flagged(&frame, SEARCH_FOCUSED).is_empty());
        assert!(flagged(&frame, SEARCH_MATCH).is_empty());
        assert!(terminal.inner.lock().search.as_ref().unwrap().focus.is_none());
    }

    #[test]
    fn focus_dropped_on_reset_even_if_text_returns() {
        let terminal = setup(100);
        terminal.feed(b"foo");
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        terminal.feed(b"\x1bcfoo");
        let frame = settle(&terminal);
        assert!(flagged(&frame, SEARCH_FOCUSED).is_empty());
        assert_eq!(flagged(&frame, SEARCH_MATCH), row(0..3, 0));
        assert!(terminal.inner.lock().search.as_ref().unwrap().focus.is_none());
    }

    #[test]
    fn focus_outside_scroll_region_never_marks_other_text() {
        let terminal = setup(100);
        terminal.feed(b"\x1b[21;1Hfoo\x1b[1;10r\x1b[10;1H");
        terminal.search("foo").unwrap();
        assert!(terminal.search_next(true));
        lines(&terminal, 0..3, |i| format!("x{i}"));
        let frame = settle(&terminal);
        let focused = flagged(&frame, SEARCH_FOCUSED);
        assert!(focused.is_empty() || chars(&frame, &focused) == "foo", "{focused:?}");
    }

    #[test]
    fn search_counts_overlaps_consistently_and_reuses_history() {
        let terminal = setup(2000);
        lines(&terminal, 0..1500, |_| "aaa".into());
        terminal.search("aa").unwrap();
        assert!(terminal.search_next(true));
        assert_eq!(terminal.search_position(), Some((1500, 1500)));
        let cache = || terminal.inner.lock().search.as_ref().unwrap().rows.as_ref().unwrap().as_ptr();
        let first = cache();
        assert!(terminal.search_next(false));
        assert_eq!(terminal.search_position(), Some((1, 1500)));
        assert_eq!(cache(), first);
        terminal.feed(b"\r\naaa");
        assert_eq!(terminal.search_position(), None);
        assert!(terminal.search_next(true));
        assert_eq!(terminal.search_position(), Some((1501, 1501)));
    }

    #[test]
    fn focused_cells_are_matches() {
        let terminal = setup(100);
        terminal.feed(b"aaa");
        terminal.search("aa").unwrap();
        assert!(terminal.search_next(true));
        let frame = terminal.acquire().unwrap();
        let focused = flagged(&frame, SEARCH_FOCUSED);
        assert_eq!(focused.len(), 2);
        let matched = flagged(&frame, SEARCH_MATCH);
        assert!(focused.iter().all(|cell| matched.contains(cell)), "{focused:?} not in {matched:?}");
    }

    #[test]
    fn link_needs_the_drawn_frame() {
        let terminal = setup(100);
        terminal.feed(b"https://a.example/");
        let drawn = settle(&terminal).header().generation;
        assert_eq!(terminal.link_at(drawn, 3, 0).as_deref(), Some("https://a.example/"));
        assert_eq!(terminal.link_at(drawn + 1, 3, 0), None);
        terminal.feed(b"\x1b[H\x1b[2Khttps://b.example/");
        let current = settle(&terminal).header().generation;
        assert!(current > drawn);
        assert_eq!(terminal.link_at(drawn, 3, 0), None);
        assert_eq!(terminal.link_at(current, 3, 0).as_deref(), Some("https://b.example/"));
        while terminal.inner.lock().deadline().is_none() {
            terminal.feed(b"");
        }
        assert_eq!(terminal.link_at(current, 3, 0), None);
        assert_eq!(link(&terminal, 3, 0).as_deref(), Some("https://b.example/"));
        let last = terminal.acquire().unwrap().header().generation;
        terminal.close();
        assert_eq!(terminal.link_at(last, 3, 0), None);
    }

    #[test]
    fn link_cut_by_scan_limit_is_not_returned() {
        let terminal = setup(1000);
        terminal.resize(TermSize { cols: 20, ..SIZE });
        terminal.feed(format!("https://example.com/{}", "a".repeat(20 * 150)).as_bytes());
        settle(&terminal);
        assert_eq!(link(&terminal, 5, 0), None);
        assert_eq!(link(&terminal, 5, 23), None);
        terminal.feed(b"\r\n");
        let url = format!("https://example.com/{}", "a".repeat(20 * 80));
        terminal.feed(format!("{} {url}", "x".repeat(20 * 50)).as_bytes());
        settle(&terminal);
        assert_eq!(link(&terminal, 5, 22), Some(url));
    }

    #[test]
    fn link_trims_punctuation_after_unmatched_paren() {
        let terminal = setup(100);
        terminal.feed(b"https://x.)");
        assert_eq!(link(&terminal, 3, 0).as_deref(), Some("https://x"));
    }

    #[test]
    fn select_out_of_bounds_does_not_publish() {
        let terminal = setup(100);
        terminal.feed(b"hello");
        settle(&terminal);
        let last_publish = || terminal.inner.lock().last_publish;
        let before = last_publish();
        terminal.select_start(SelectionKind::Simple, 80, 0, Side::Left);
        terminal.select_update(0, 24, Side::Left);
        assert_eq!(last_publish(), before);
        terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
        assert_ne!(last_publish(), before);
    }

    #[test]
    fn long_wrapped_line_probe_is_capped() {
        let terminal = setup(1000);
        terminal.resize(TermSize { cols: 20, ..SIZE });
        terminal.feed("x".repeat(20 * 400).as_bytes());
        terminal.feed(b"foo");
        terminal.search("foo").unwrap();
        assert_eq!(flagged(&terminal.acquire().unwrap(), SEARCH_MATCH).len(), 3);
        let inner = terminal.inner.lock();
        let bottom = inner.term.bottommost_line();
        let (start, end) = crate::hint::logical_line(&inner.term, Line(0));
        assert_eq!((start, end), (Point::new(Line(-100), Column(0)), Point::new(bottom, Column(19))));
        let (start, _) = crate::hint::logical_line(&inner.term, bottom);
        assert_eq!(start.line, bottom - 100usize);
    }

    fn top(terminal: &Terminal) -> String {
        let frame = terminal.acquire().unwrap();
        chars(&frame, &row(0..usize::from(frame.header().cols), 0)).trim_end().to_owned()
    }

    fn prompts(terminal: &Terminal, tail: &str) {
        for n in 1..=3 {
            terminal.feed(format!("\x1b]133;A\x07p{n}$ run{tail}\r\n").as_bytes());
            lines(terminal, 0..30, |line| format!("out {n}.{line}"));
        }
    }

    #[test]
    fn jump_prompt_walks_marked_rows() {
        let terminal = setup(100);
        prompts(&terminal, "");
        for expect in ["p3$ run", "p2$ run", "p1$ run"] {
            assert!(terminal.jump_prompt(false));
            assert_eq!(top(&terminal), expect);
        }
        assert!(!terminal.jump_prompt(false));
        assert_eq!(top(&terminal), "p1$ run");
        for expect in ["p2$ run", "p3$ run"] {
            assert!(terminal.jump_prompt(true));
            assert_eq!(top(&terminal), expect);
        }
        assert!(terminal.jump_prompt(true));
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
        assert!(!terminal.jump_prompt(true));
    }

    #[test]
    fn jump_prompt_without_marks() {
        let terminal = setup(100);
        lines(&terminal, 0..100, |line| format!("out {line}"));
        assert!(!terminal.jump_prompt(false));
        assert!(!terminal.jump_prompt(true));
        terminal.scroll_display(5);
        assert!(terminal.jump_prompt(true));
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
    }

    #[test]
    fn prompt_marks_survive_a_reflow() {
        let terminal = setup(100);
        prompts(&terminal, &format!(" {}", "x".repeat(60)));
        for (cols, shown) in [(40, 32), (80, 60)] {
            terminal.scroll_to_bottom();
            terminal.resize(TermSize { cols, ..SIZE });
            assert!(terminal.jump_prompt(false));
            assert_eq!(top(&terminal), format!("p3$ run {}", "x".repeat(shown)));
        }
    }

    #[test]
    fn clearing_the_screen_keeps_marks_and_clearing_the_history_drops_them() {
        let terminal = setup(100);
        terminal.feed(b"\x1b]133;A\x07p1$ run\r\nout\r\n");
        terminal.feed(b"\x1b[H\x1b[2J");
        assert!(terminal.jump_prompt(false));
        assert_eq!(top(&terminal), "p1$ run");
        terminal.scroll_to_bottom();
        terminal.feed(b"\x1b[3J");
        assert!(!terminal.jump_prompt(false));
    }

    #[test]
    fn erasing_a_line_and_a_reset_drop_marks() {
        let terminal = setup(100);
        terminal.feed(b"\x1b]133;A\x07p1$ run\r\x1b[2K");
        lines(&terminal, 0..60, |line| format!("out {line}"));
        assert!(!terminal.jump_prompt(false));

        let terminal = setup(100);
        prompts(&terminal, "");
        terminal.feed(b"\x1bc");
        lines(&terminal, 0..60, |line| format!("out {line}"));
        assert!(!terminal.jump_prompt(false));
    }

    #[test]
    fn evicted_history_takes_its_marks() {
        let terminal = setup(100);
        terminal.feed(b"\x1b]133;A\x07p1$ run\r\n");
        lines(&terminal, 0..500, |line| format!("out {line}"));
        assert!(!terminal.jump_prompt(false));
    }

    #[test]
    fn marks_on_the_primary_screen_survive_the_alternate_screen() {
        let terminal = setup(100);
        prompts(&terminal, "");
        terminal.feed(b"\x1b[?1049h");
        lines(&terminal, 0..5, |line| format!("alt {line}"));
        terminal.feed(b"\x1b[?1049l");
        assert!(terminal.jump_prompt(false));
        assert_eq!(top(&terminal), "p3$ run");
    }
}
