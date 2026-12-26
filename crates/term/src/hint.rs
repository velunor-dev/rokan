//! Regex matches for search highlighting and URL detection.
//!
//! Adapted from the Alacritty application, git commit `94e7c8874e526b1e67b349d9ba30ddf81669119e`
//! (Apache-2.0): `URL_REGEX` is copied from `alacritty/src/config/ui_config.rs`; `visible_matches`
//! is `visible_regex_match_iter` and `PostProcessor` is `HintPostProcessor` from
//! `alacritty/src/display/hint.rs`, which trims unbalanced closing brackets and trailing
//! delimiters (`.,:;?!([\'`) off a match.
//!
//! Changes from upstream: after cutting an unmatched `)` or `]`, the trailing-delimiter loop starts
//! from the character now at the end, so `https://x.)` gives `https://x` (upstream keeps the `.`).
//! Cap soft-wrap probing in both directions. Search copied logical lines to avoid a grid walk
//! per match on every publish. Map byte boundaries back to whole cells including leading wide
//! spacers. Adjacent matches may merge for highlighting. Keep RegexIter for empty matches,
//! look-around and ambiguous wide-character boundaries where its grid walk differs from line
//! splitting.
//!
//! shortcut: `url_at` only looks `MAX_SEARCH_LINES` lines up and down from the point, so a URL
//! that starts or ends further away along one soft-wrapped line is not found: when the regex match
//! touches a bound where the logical line goes on, `url_at` returns `None` rather than a cut URL;
//! raise the limit or scan the whole logical line if such URLs turn out to matter.

use std::ops::RangeInclusive;

use regex_automata::hybrid::dfa::{Cache, DFA};
use regex_automata::{Anchored, Input};

use crate::grid::{BidirectionalIterator, Dimensions};
use crate::index::{Boundary, Column, Direction, Line, Point};
use crate::term::Term;
use crate::term::cell::Flags;
use crate::term::search::{Match, RegexIter, RegexSearch};

pub(crate) const MAX_SEARCH_LINES: usize = 100;

pub(crate) const URL_REGEX: &str = "(ipfs:|ipns:|magnet:|mailto:|gemini://|gopher://|https://|http://|news:|file:|git://|ssh:|ftp://)\
                                    [^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{-}\\^⟨⟩`\\\\]+";

pub(crate) fn visible_matches<T>(term: &Term<T>, regex: &mut RegexSearch) -> Vec<Match> {
    let viewport_start = Line(-(term.grid().display_offset() as i32));
    let viewport_end = viewport_start + term.bottommost_line();
    let (start, _) = logical_line(term, viewport_start);
    let (_, end) = logical_line(term, viewport_end);
    if regex.right_dfas().is_none() {
        return RegexIter::new(start, end, Direction::Right, term, regex)
            .skip_while(|rm| rm.end().line < viewport_start)
            .take_while(|rm| rm.start().line <= viewport_end)
            .collect();
    }
    let mut matches = line_matches(term, regex, start.line, end.line, viewport_end);
    matches.drain(..matches.partition_point(|rm| rm.end().line < viewport_start));
    matches
}

fn line_matches<T>(term: &Term<T>, regex: &mut RegexSearch, top: Line, bottom: Line, last_visible: Line) -> Vec<Match> {
    let last_column = term.last_column();
    let (mut matches, mut text, mut chars) = (Vec::new(), String::new(), Vec::new());
    let mut line = top;
    while line <= bottom {
        let first = line;
        let mut quirk = false;
        loop {
            let wrapped = line < bottom && wraps(term, line);
            let leading = term.grid()[line][last_column].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER);
            let next_wide = line < bottom && term.grid()[line + 1usize][Column(0)].flags.contains(Flags::WIDE_CHAR);
            quirk |= leading && !(wrapped && next_wide);
            if line == bottom || !(wrapped || next_wide || leading) {
                break;
            }
            quirk |= !wrapped;
            line += 1;
        }
        match (quirk, regex.right_dfas()) {
            (false, Some(dfas)) => scan_line(term, dfas, first..=line, last_visible, &mut text, &mut chars, &mut matches),
            _ => matches.extend(
                RegexIter::new(Point::new(first, Column(0)), Point::new(line, last_column), Direction::Right, term, regex)
                    .take_while(|rm| rm.start().line <= last_visible),
            ),
        }
        line += 1;
    }
    matches
}

fn scan_line<T>(
    term: &Term<T>,
    [(forward_dfa, forward_cache), (reverse_dfa, reverse_cache)]: [(&DFA, &mut Cache); 2],
    lines: RangeInclusive<Line>,
    last_visible: Line,
    text: &mut String,
    chars: &mut Vec<(u32, u32, u32)>,
    matches: &mut Vec<Match>,
) {
    let (cols, top) = (term.columns(), *lines.start());
    let point = |index: u32| Point::new(top + index as usize / cols, Column(index as usize % cols));
    text.clear();
    chars.clear();
    let mut leading = None;
    for line in top.0..=lines.end().0 {
        let row = &term.grid()[Line(line)];
        let base = (line - top.0) as usize * cols;
        let mut col = 0;
        while col < cols {
            let (cell, index) = (&row[Column(col)], (base + col) as u32);
            if cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                leading = Some(index);
            } else {
                let wide = cell.flags.contains(Flags::WIDE_CHAR) && col + 1 < cols;
                let first = leading.take().filter(|_| wide).unwrap_or(index);
                chars.push((text.len() as u32, first, index + u32::from(wide)));
                text.push(cell.c);
                col += usize::from(wide);
            }
            col += 1;
        }
    }
    let text = text.as_bytes();
    let (mut origin, mut cursor, mut span) = (0, 0, None::<(u32, u32)>);
    while let Some(end) = search_forward(forward_dfa, forward_cache, &text[origin..]).map(|end| origin + end)
        && let Some(start) = search_reverse(reverse_dfa, reverse_cache, &text[origin..end]).map(|start| origin + start)
    {
        while (chars[cursor].0 as usize) < start {
            cursor += 1;
        }
        let first = chars[cursor].1;
        if point(first).line > last_visible {
            break;
        }
        while chars.get(cursor).is_some_and(|c| (c.0 as usize) < end) {
            cursor += 1;
        }
        let last = chars[cursor - 1].2;
        span = match span {
            Some((from, to)) if to + 1 == first => Some((from, last)),
            Some((from, to)) => {
                matches.push(point(from)..=point(to));
                Some((first, last))
            }
            None => Some((first, last)),
        };
        origin = end;
    }
    matches.extend(span.map(|(from, to)| point(from)..=point(to)));
}

fn char_start(text: &[u8], offset: usize) -> bool {
    text.get(offset).is_none_or(|byte| byte & 0xC0 != 0x80)
}

fn search_forward(dfa: &DFA, cache: &mut Cache, text: &[u8]) -> Option<usize> {
    let mut state = dfa.start_state_forward(cache, &Input::new(&[])).ok()?;
    let mut end = None;
    for (offset, &byte) in text.iter().enumerate() {
        state = dfa.next_state(cache, state, byte).ok()?;
        if state.is_match() && char_start(text, offset) {
            end = Some(offset);
        } else if state.is_dead() {
            return end;
        }
    }
    state = dfa.next_eoi_state(cache, state).ok()?;
    if state.is_match() { Some(text.len()) } else { end }
}

fn search_reverse(dfa: &DFA, cache: &mut Cache, text: &[u8]) -> Option<usize> {
    let mut state = dfa.start_state_forward(cache, &Input::new(&[]).anchored(Anchored::Yes)).ok()?;
    let mut start = None;
    for (offset, &byte) in text.iter().enumerate().rev() {
        state = dfa.next_state(cache, state, byte).ok()?;
        if state.is_match() && char_start(text, offset + 1) {
            start = Some(offset + 1);
        } else if state.is_dead() {
            return start;
        }
    }
    state = dfa.next_eoi_state(cache, state).ok()?;
    if state.is_match() { Some(0) } else { start }
}

fn wraps<T>(term: &Term<T>, line: Line) -> bool {
    term.grid()[line][term.last_column()].flags.contains(Flags::WRAPLINE)
}

pub(crate) fn logical_line<T>(term: &Term<T>, line: Line) -> (Point, Point) {
    let wraps = |line: Line| wraps(term, line);
    let top = term.topmost_line().max(line - MAX_SEARCH_LINES);
    let bottom = term.bottommost_line().min(line + MAX_SEARCH_LINES);
    let (mut start, mut end) = (line, line);
    while start > top && wraps(start - 1) {
        start -= 1;
    }
    while end < bottom && wraps(end) {
        end += 1;
    }
    (Point::new(start, Column(0)), Point::new(end, term.last_column()))
}

pub(crate) fn url_at<T>(term: &Term<T>, regex: &mut RegexSearch, point: Point) -> Option<Match> {
    let (start, end) = logical_line(term, point.line);
    let regex_match = RegexIter::new(start, end, Direction::Right, term, regex).find(|rm| rm.contains(&point))?;
    let cut_start = *regex_match.start() == start && start.line > term.topmost_line() && wraps(term, start.line - 1);
    let cut_end = *regex_match.end() == end && end.line < term.bottommost_line() && wraps(term, end.line);
    if cut_start || cut_end {
        return None;
    }
    PostProcessor::new(term, regex, regex_match).find(|rm| rm.contains(&point))
}

struct PostProcessor<'a, T> {
    regex: &'a mut RegexSearch,
    term: &'a Term<T>,
    next_match: Option<Match>,
    start: Point,
    end: Point,
}

impl<'a, T> PostProcessor<'a, T> {
    fn new(term: &'a Term<T>, regex: &'a mut RegexSearch, regex_match: Match) -> Self {
        let mut post_processor = Self {
            next_match: None,
            start: *regex_match.start(),
            end: *regex_match.end(),
            term,
            regex,
        };
        post_processor.next_processed_match(regex_match);
        post_processor
    }

    fn hint_post_processing(&self, regex_match: &Match) -> Option<Match> {
        let mut iter = self.term.grid().iter_from(*regex_match.start());

        let mut c = iter.cell().c;

        let end = *regex_match.end();
        let mut open_parents = 0;
        let mut open_brackets = 0;
        loop {
            match c {
                '(' => open_parents += 1,
                '[' => open_brackets += 1,
                ')' => {
                    if open_parents == 0 {
                        if let Some(indexed) = iter.prev() {
                            c = indexed.cell.c;
                        }
                        break;
                    } else {
                        open_parents -= 1;
                    }
                }
                ']' => {
                    if open_brackets == 0 {
                        if let Some(indexed) = iter.prev() {
                            c = indexed.cell.c;
                        }
                        break;
                    } else {
                        open_brackets -= 1;
                    }
                }
                _ => (),
            }

            if iter.point() == end {
                break;
            }

            match iter.next() {
                Some(indexed) => c = indexed.cell.c,
                None => break,
            }
        }

        let start = *regex_match.start();
        while iter.point() != start {
            if !matches!(c, '.' | ',' | ':' | ';' | '?' | '!' | '(' | '[' | '\'') {
                break;
            }

            match iter.prev() {
                Some(indexed) => c = indexed.cell.c,
                None => break,
            }
        }

        if start > iter.point() { None } else { Some(start..=iter.point()) }
    }

    fn next_processed_match(&mut self, mut regex_match: Match) {
        self.next_match = loop {
            if let Some(next_match) = self.hint_post_processing(&regex_match) {
                self.start = next_match.end().add(self.term, Boundary::Grid, 1);
                break Some(next_match);
            }

            self.start = regex_match.start().add(self.term, Boundary::Grid, 1);
            if self.start > self.end {
                return;
            }

            match self.term.regex_search_right(self.regex, self.start, self.end) {
                Some(rm) => regex_match = rm,
                None => return,
            }
        };
    }
}

impl<T> Iterator for PostProcessor<'_, T> {
    type Item = Match;

    fn next(&mut self) -> Option<Self::Item> {
        let next_match = self.next_match.take()?;

        if self.start <= self.end
            && let Some(rm) = self.term.regex_search_right(self.regex, self.start, self.end)
        {
            self.next_processed_match(rm);
        }

        Some(next_match)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corpus::{MIXED_ANSI_SEED, mixed_ansi};
    use crate::event::VoidListener;
    use crate::grid::Scroll;
    use crate::session::TermSize;
    use crate::term::Config;
    use crate::vte::ansi::Processor;

    fn upstream_matches<T>(term: &Term<T>, regex: &mut RegexSearch) -> Vec<Match> {
        let top = Line(-(term.grid().display_offset() as i32));
        let bottom = top + term.bottommost_line();
        let (start, _) = logical_line(term, top);
        let (_, end) = logical_line(term, bottom);
        RegexIter::new(start, end, Direction::Right, term, regex)
            .skip_while(|rm| rm.end().line < top)
            .take_while(|rm| rm.start().line <= bottom)
            .collect()
    }

    fn cells<T>(term: &Term<T>, matches: Vec<Match>) -> Vec<Point> {
        let mut cells = Vec::new();
        for found in matches {
            let mut point = *found.start();
            cells.push(point);
            while point < *found.end() {
                point = point.add(term, Boundary::None, 1);
                cells.push(point);
            }
        }
        let top = Line(-(term.grid().display_offset() as i32));
        cells.retain(|point| (top..=top + term.bottommost_line()).contains(&point.line));
        cells
    }

    fn term_with(cols: usize, rows: usize, scrollback: usize, input: &[u8]) -> (Term<VoidListener>, Processor) {
        let size = TermSize {
            cols: cols as u16,
            rows: rows as u16,
            cell_width: 8,
            cell_height: 16,
        };
        let config = Config {
            scrolling_history: scrollback,
            ..Default::default()
        };
        let mut term = Term::new(config, &size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, input);
        (term, parser)
    }

    fn assert_agrees<T>(term: &Term<T>, pattern: &str) -> usize {
        let mut regex = RegexSearch::new(pattern).unwrap();
        assert!(regex.right_dfas().is_some(), "{pattern:?}");
        let fast = cells(term, visible_matches(term, &mut regex));
        assert_eq!(fast, cells(term, upstream_matches(term, &mut regex)), "{pattern:?}");
        fast.len()
    }

    #[test]
    fn line_matches_agree_with_upstream() {
        let corpus = mixed_ansi(MIXED_ANSI_SEED, 1 << 20);
        let patterns = [
            "e",
            "the",
            "rokan|frame",
            "中",
            "[0-9]+",
            "Error",
            "e\u{301}",
            "link",
            "-> ",
            "\\w+",
            "s.c/m",
            "漢字 ",
            "👩.💻",
            ".",
        ];
        for (cols, rows) in [(80, 24), (13, 7)] {
            let (mut term, mut parser) = term_with(cols, rows, 1000, b"");
            let mut compared = 0;
            for chunk in corpus.chunks(32 << 10) {
                parser.advance(&mut term, chunk);
                for scroll in [Scroll::Bottom, Scroll::Delta(5), Scroll::Top] {
                    term.scroll_display(scroll);
                    compared += patterns.iter().map(|pattern| assert_agrees(&term, pattern)).sum::<usize>();
                }
                term.scroll_display(Scroll::Bottom);
            }
            assert!(compared > 1000, "{compared} cells compared at {cols}x{rows}");
        }
    }

    #[test]
    fn wide_char_after_hard_break_agrees_with_upstream() {
        let (term, _) = term_with(3, 2, 0, "  a\r\n中b".as_bytes());
        assert_agrees(&term, "a中|b");
        assert_agrees(&term, "b");
    }

    #[test]
    fn stale_leading_spacer_agrees_with_upstream() {
        let (term, _) = term_with(3, 3, 0, "ab中\x1b[2;1H\x1b[2Kxyz\r\nlnk".as_bytes());
        assert!(term.grid()[Line(0)][Column(2)].flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
        assert!(!term.grid()[Line(1)][Column(0)].flags.contains(Flags::WIDE_CHAR));
        for pattern in ["x", "y", "xy", "bx", "z", "l"] {
            assert_agrees(&term, pattern);
        }
    }

    #[test]
    fn lookaround_and_empty_matching_patterns_use_upstream_search() {
        for pattern in ["a*", "x?", "(?m)^", "^\\w+", "e$", "(?-u:\\b)the"] {
            assert!(RegexSearch::new(pattern).unwrap().right_dfas().is_none(), "{pattern:?}");
        }
    }
}
