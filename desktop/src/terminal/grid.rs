//! Terminal row layout ported from RowLayout.swift. Colors are already resolved by frame.rs.
//! Isolate wide and combining text so shaping can fit it to its cells without shifting later
//! columns.
//!
//! `pieces` decides what has to be shaped together. In JetBrains Mono a character changes shape beside another one in
//! a stretch of symbols, for a colon between capitals or digits, for a backtick after a capital, and for a slash beside a
//! space, since /\ is only joined when it stands free. Letters of scripts that join or run from right to left, the Greek
//! accents that follow a capital, and combining marks never stand alone, so a run with one of them stays whole.
//!
//! shortcut: a ligature that needs letters or digits, as some coding fonts have for www, is not drawn, and <-1> gets
//! the arrow that JetBrains Mono leaves out there; shape such words whole if users ask for it
//!
//! `FOLLOW_FOREGROUND` repeats the core's sentinel for "underline in the text color"; `rokan-term`
//! exports it only through its C header.
//!
//! shortcut: double, dotted and dashed underlines are reported as a plain underline, until GPUI supports their stroke styles.

use rokan_term::frame::{
    BOLD, CellExtra, DASHED_UNDERLINE, DOTTED_UNDERLINE, DOUBLE_UNDERLINE, Frame, HIDDEN, HYPERLINK, ITALIC, LEADING_WIDE_SPACER, SEARCH_FOCUSED, SEARCH_MATCH,
    SELECTED, STRIKEOUT, UNDERCURL, UNDERLINE, WIDE, WIDE_SPACER,
};

const FOLLOW_FOREGROUND: u32 = 0xFFFF_FFFF;
pub(super) const LINK: u32 = 0xFF00_0003;
pub(super) const MATCH: u32 = 0xFF00_0001;
pub(super) const FOCUSED: u32 = 0xFF00_0002;
const UNDERLINES: u32 = HYPERLINK | UNDERLINE | DOUBLE_UNDERLINE | UNDERCURL | DOTTED_UNDERLINE | DASHED_UNDERLINE;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Underline {
    pub color: u32,
    pub wavy: bool,
}

pub struct Run {
    pub col: u16,
    pub cells: u16,
    pub text: String,
    pub fg: u32,
    pub bold: bool,
    pub italic: bool,
    pub fixed: bool,
    pub underline: Option<Underline>,
    pub strikeout: bool,
}

pub struct BgSpan {
    pub col: u16,
    pub cells: u16,
    pub color: u32,
}

pub struct RowModel {
    pub text: String,
    pub runs: Vec<Run>,
    pub backgrounds: Vec<BgSpan>,
}

#[derive(Clone, Copy)]
pub struct CursorModel {
    pub col: u16,
    pub row: u16,
    pub shape: u8,
    pub blinking: bool,
    pub color: u32,
}

fn zerowidth<'a>(frame: &'a Frame, extra: &CellExtra) -> &'a str {
    frame
        .strings()
        .get(extra.zerowidth_offset as usize..)
        .and_then(|rest| rest.get(..extra.zerowidth_len as usize))
        .and_then(|bytes| str::from_utf8(bytes).ok())
        .unwrap_or_default()
}

pub fn layout_row(frame: &Frame, row: u16, selection: u32) -> RowModel {
    let header = frame.header();
    let cells = frame.cells().chunks(header.cols.into()).nth(row.into()).unwrap_or_default();
    let end = cells
        .iter()
        .rposition(|c| !matches!(c.ch, 0 | 32) || c.flags != 0 || c.extra != 0 || c.bg != header.background);
    let cells = &cells[..end.map_or(0, |i| i + 1)];
    let mut model = RowModel {
        text: String::with_capacity(cells.len()),
        runs: Vec::new(),
        backgrounds: Vec::new(),
    };
    for (col, cell) in (0..).zip(cells) {
        let mut background = |color| match model.backgrounds.last_mut() {
            Some(span) if span.color == color && span.col + span.cells == col => span.cells += 1,
            _ => model.backgrounds.push(BgSpan { col, cells: 1, color }),
        };
        if cell.flags & SELECTED != 0 {
            background(selection);
        } else if cell.bg != header.background {
            background(cell.bg);
        }
        let focused = cell.flags & SEARCH_FOCUSED != 0;
        if cell.flags & (SEARCH_MATCH | SEARCH_FOCUSED) != 0 {
            background(if focused { FOCUSED } else { MATCH });
        }
        let fg = if focused { header.background } else { cell.fg };
        if cell.flags & WIDE_SPACER != 0 {
            continue;
        }
        let ch = match char::from_u32(cell.ch) {
            Some('\0') => ' ',
            Some(ch) => ch,
            None => char::REPLACEMENT_CHARACTER,
        };
        if cell.flags & HIDDEN != 0 {
            model.text.push(' ');
            continue;
        }
        let extra = cell.extra.checked_sub(1).and_then(|index| frame.extras().get(index as usize));
        let zerowidth = extra.map_or("", |e| zerowidth(frame, e));
        model.text.push(ch);
        if !zerowidth.is_empty() {
            model.text.push_str(zerowidth);
        }
        let underline = (cell.flags & UNDERLINES != 0).then(|| Underline {
            color: extra
                .map(|e| e.underline_color)
                .filter(|color| *color != FOLLOW_FOREGROUND)
                .unwrap_or(if cell.flags & HYPERLINK != 0 { LINK } else { fg }),
            wavy: cell.flags & UNDERCURL != 0,
        });
        let strikeout = cell.flags & STRIKEOUT != 0;
        let blank = ch == ' ' && zerowidth.is_empty() && underline.is_none() && !strikeout;
        if blank || cell.flags & LEADING_WIDE_SPACER != 0 {
            continue;
        }
        let (wide, bold, italic) = (cell.flags & WIDE != 0, cell.flags & BOLD != 0, cell.flags & ITALIC != 0);
        let fixed = !wide && zerowidth.is_empty();
        let style = (fg, bold, italic, underline, strikeout);
        match model.runs.last_mut() {
            Some(run) if fixed && run.fixed && run.col + run.cells == col && (run.fg, run.bold, run.italic, run.underline, run.strikeout) == style => {
                run.cells += 1;
                run.text.push(ch);
            }
            _ => model.runs.push(Run {
                col,
                cells: if wide { 2 } else { 1 },
                text: format!("{ch}{zerowidth}"),
                fg,
                bold,
                italic,
                fixed,
                underline,
                strikeout,
            }),
        }
    }
    model.text.truncate(model.text.trim_end_matches(' ').len());
    model
}

fn stands_alone(ch: char) -> bool {
    matches!(ch, ' '..='~' | 'À'..='Þ' | 'à'..='\u{24F}' | '\u{370}'..='\u{383}' | '\u{386}'..='\u{482}' | '\u{48A}'..='\u{52F}' | '\u{2500}'..='\u{28FF}')
}

fn joined(a: char, b: char) -> bool {
    a.is_ascii_punctuation() && b.is_ascii_punctuation()
        || [a, b].iter().any(|ch| matches!(ch, ':' | '`'))
        || matches!((a, b), (' ', '/' | '\\') | ('/' | '\\', ' '))
}

pub fn pieces(text: &str) -> impl Iterator<Item = (u16, &str)> {
    let whole = !text.chars().all(stands_alone);
    let (mut rest, mut col) = (text, 0);
    std::iter::from_fn(move || {
        let mut chars = rest.char_indices();
        let (_, mut last) = chars.next()?;
        let (start, mut end) = (col, rest.len());
        col += 1;
        for (index, ch) in chars {
            if !whole && !joined(last, ch) {
                end = index;
                break;
            }
            last = ch;
            col += 1;
        }
        let (piece, after) = rest.split_at(end);
        rest = after;
        Some((start, piece))
    })
}

pub fn cursor(frame: &Frame) -> CursorModel {
    let header = frame.header();
    CursorModel {
        col: header.cursor.col,
        row: header.cursor.row,
        shape: header.cursor.shape,
        blinking: header.cursor.blinking != 0,
        color: header.cursor_color,
    }
}

pub fn grid_for(width: f32, height: f32, pad: f32, cell_width: f32, cell_height: f32) -> (u16, u16) {
    let fit = |extent: f32, cell: f32, least: f32| ((extent - 2.0 * pad) / cell).floor().max(least) as u16;
    (fit(width, cell_width, 2.0), fit(height, cell_height, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rokan_term::corpus::fixtures;
    use rokan_term::frame::{BOLD, Cell, ITALIC, LEADING_WIDE_SPACER, SELECTED, WIDE, WIDE_SPACER};
    use rokan_term::interact::{SelectionKind, Side};
    use rokan_term::palette::Palette;
    use rokan_term::session::{OutboundRx, TermSize, Terminal, outbound_channel};
    use std::sync::Arc;

    const SELECTION: u32 = 0x00AB_CDEF;

    fn terminal(cols: u16, rows: u16) -> (Arc<Terminal>, OutboundRx) {
        let (tx, rx) = outbound_channel(64);
        let size = TermSize {
            cols,
            rows,
            cell_width: 8,
            cell_height: 16,
        };
        (Terminal::new(size, Palette::default(), 0, tx, Box::new(|_| {})), rx)
    }

    fn fed(input: &str) -> Arc<Frame> {
        let (terminal, _rx) = terminal(20, 2);
        terminal.feed(input.as_bytes());
        terminal.flush_pending();
        terminal.acquire().unwrap()
    }

    fn zerowidth<'a>(frame: &'a Frame, cell: &Cell) -> &'a str {
        cell.extra.checked_sub(1).map_or("", |index| {
            let extra = frame.extras()[index as usize];
            let bytes = &frame.strings()[extra.zerowidth_offset as usize..][..extra.zerowidth_len as usize];
            std::str::from_utf8(bytes).unwrap()
        })
    }

    #[test]
    fn smoke_terminal_preserves_utf8_and_blank_rows() {
        let frame = fed("中文 在");
        let mut text = String::new();
        crate::smoke_terminal::screen(&frame, &mut text);
        assert_eq!(text.lines().map(str::trim_end).collect::<Vec<_>>(), ["中文 在", ""]);
    }

    #[test]
    fn smoke_terminal_wrap_requires_complete_output_after_echo() {
        use crate::smoke_terminal::{screen, wrap_command, wrapped_output};

        let (term, _rx) = terminal(80, 24);
        let (command, expected) = wrap_command("0123456789abcdef");
        assert_eq!(command.len(), 148);
        assert_eq!(expected.len(), 128);
        let echo = format!("PS C:\\张 三> {command}\r\n");
        let mut text = String::new();
        for (input, matched) in [(echo.as_str(), false), (&expected[..127], false), (&expected[127..], true)] {
            term.feed(input.as_bytes());
            term.flush_pending();
            let frame = term.acquire().unwrap();
            screen(&frame, &mut text);
            assert_eq!(wrapped_output(&text, &expected, frame.header().cols.into()), matched, "{text}");
        }
    }

    #[test]
    fn fixtures_match_frame_and_rows() {
        let fixtures = fixtures();
        assert!(!fixtures.is_empty());
        for fixture in fixtures {
            let (terminal, _rx) = terminal(fixture.cols, fixture.rows);
            terminal.feed(fixture.input);
            if let Some(((start_col, start_row), (end_col, end_row))) = fixture.selection {
                terminal.select_start(SelectionKind::Simple, start_col, start_row, Side::Left);
                terminal.select_update(end_col, end_row, Side::Right);
            }
            terminal.flush_pending();
            let frame = terminal.acquire().unwrap();
            let background = frame.header().background;
            for expect in fixture.expect_cells {
                let at = format!("{} at ({}, {})", fixture.name, expect.col, expect.row);
                let cell = &frame.cells()[usize::from(expect.row) * usize::from(fixture.cols) + usize::from(expect.col)];
                assert_eq!(
                    (char::from_u32(cell.ch).unwrap(), zerowidth(&frame, cell), cell.fg, cell.bg, cell.flags),
                    (expect.ch, expect.zerowidth, expect.fg, expect.bg, expect.flags),
                    "{at}"
                );
                let model = layout_row(&frame, expect.row, SELECTION);
                let starting = model.runs.iter().find(|run| run.col == expect.col);
                let cluster = format!("{}{}", expect.ch, expect.zerowidth);
                let run = if expect.flags & (WIDE_SPACER | LEADING_WIDE_SPACER) != 0 {
                    assert!(starting.is_none(), "{at}");
                    None
                } else if expect.flags & WIDE != 0 || !expect.zerowidth.is_empty() {
                    let run = starting.unwrap_or_else(|| panic!("{at}"));
                    let cells = if expect.flags & WIDE != 0 { 2 } else { 1 };
                    assert_eq!((run.cells, run.fixed, run.text.as_str()), (cells, false, cluster.as_str()), "{at}");
                    Some(run)
                } else if expect.ch != ' ' {
                    let covering = model.runs.iter().find(|run| (run.col..run.col + run.cells).contains(&expect.col));
                    let run = covering.unwrap_or_else(|| panic!("{at}"));
                    assert!(run.fixed, "{at}");
                    assert_eq!(run.text.chars().nth(usize::from(expect.col - run.col)), Some(expect.ch), "{at}");
                    Some(run)
                } else {
                    None
                };
                if let Some(run) = run {
                    assert_eq!(
                        (run.fg, run.bold, run.italic),
                        (expect.fg, expect.flags & BOLD != 0, expect.flags & ITALIC != 0),
                        "{at}"
                    );
                }
                let color = if expect.flags & SELECTED != 0 {
                    Some(SELECTION)
                } else {
                    (expect.bg != background).then_some(expect.bg)
                };
                let span = model.backgrounds.iter().find(|span| (span.col..span.col + span.cells).contains(&expect.col));
                assert_eq!(span.map(|span| span.color), color, "{at}");
            }
            let cursor = cursor(&frame);
            assert_eq!((cursor.col, cursor.row, cursor.shape), fixture.expect_cursor, "{}", fixture.name);
        }
    }

    #[test]
    fn only_text_that_changes_together_is_joined() {
        for (text, expect) in [
            ("a1/b", vec![(0, "a"), (1, "1"), (2, "/"), (3, "b")]),
            ("a->b", vec![(0, "a"), (1, "->"), (3, "b")]),
            ("12:34", vec![(0, "1"), (1, "2:3"), (4, "4")]),
            ("xA`b", vec![(0, "x"), (1, "A`b")]),
            ("é│я", vec![(0, "é"), (1, "│"), (2, "я")]),
            ("אב12", vec![(0, "אב12")]),
            ("Aß", vec![(0, "Aß")]),
            ("e\u{301}", vec![(0, "e\u{301}")]),
            ("a\u{ad}", vec![(0, "a\u{ad}")]),
            ("⚠\u{fe0f}", vec![(0, "⚠\u{fe0f}")]),
        ] {
            assert_eq!(pieces(text).collect::<Vec<_>>(), expect);
        }
    }

    #[test]
    fn pieces_shape_like_their_run() {
        let text = gpui_kit::platform::current_text_system();
        text.add_fonts(crate::FONTS.map(std::borrow::Cow::Borrowed).into()).unwrap();
        let regular = gpui_kit::font("JetBrains Mono");
        let symbols: Vec<_> = ('!'..='~').filter(char::is_ascii_punctuation).collect();
        let mut runs: Vec<String> = Vec::new();
        for (before, after) in ["a", "A", "0"].iter().flat_map(|before| ["b", "F", "9"].map(|after| (before, after))) {
            for a in &symbols {
                runs.push(format!("{before}{a}{after}"));
                runs.extend(symbols.iter().map(|b| format!("{before}{a}{b}{after}")));
            }
        }
        runs.extend(
            [
                "fi",
                "www",
                "0xFF",
                "12:34:56",
                "é×я│█",
                "ABß",
                "http://a::b/c?d=e&&f",
                "a /\\ b",
                "a \\/ b",
                "Α΄Β",
                "α΄΄β",
            ]
            .map(String::from),
        );
        for face in [regular.clone(), regular.clone().bold(), regular.clone().italic(), regular.bold().italic()] {
            let font_id = text.font_id(&face).unwrap();
            let shape = |piece: &str| -> Vec<_> {
                let line = text.layout_line(piece, gpui_kit::px(13.), &[gpui_kit::FontRun { len: piece.len(), font_id }]);
                line.runs
                    .iter()
                    .flat_map(|run| run.glyphs.iter().map(|glyph| (run.font_id, glyph.id)))
                    .collect()
            };
            for run in &runs {
                let apart: Vec<_> = pieces(run).flat_map(|(_, piece)| shape(piece)).collect();
                assert_eq!(apart, shape(run), "{run}");
            }
        }
    }

    #[test]
    fn combining_cell_is_own_run() {
        let model = layout_row(&fed("e\u{301}x"), 0, SELECTION);
        let runs: Vec<_> = model.runs.iter().map(|run| (run.col, run.cells, run.text.as_str(), run.fixed)).collect();
        assert_eq!(runs, [(0, 1, "e\u{301}", false), (1, 1, "x", true)]);
    }

    #[test]
    fn blank_cells_break_runs() {
        let model = layout_row(&fed("ab  cd"), 0, SELECTION);
        let runs: Vec<_> = model.runs.iter().map(|run| (run.col, run.cells, run.text.as_str())).collect();
        assert_eq!(runs, [(0, 2, "ab"), (4, 2, "cd")]);
        assert_eq!(model.text, "ab  cd");
    }

    #[test]
    fn underlined_blank_keeps_its_run() {
        let model = layout_row(&fed("a\u{1b}[4m \u{1b}[0mb"), 0, SELECTION);
        let runs: Vec<_> = model.runs.iter().map(|run| (run.col, run.text.as_str(), run.underline.is_some())).collect();
        assert_eq!(runs, [(0, "a", false), (1, " ", true), (2, "b", false)]);
    }

    #[test]
    fn background_spans_merge() {
        let model = layout_row(&fed("\u{1b}[41m  \u{1b}[42m \u{1b}[0m"), 0, SELECTION);
        let spans: Vec<_> = model.backgrounds.iter().map(|span| (span.col, span.cells)).collect();
        assert_eq!(spans, [(0, 2), (2, 1)]);
        assert_ne!(model.backgrounds[0].color, model.backgrounds[1].color);
        assert!(model.runs.is_empty());
    }

    #[test]
    fn grid_for_cases() {
        assert_eq!(grid_for(100.0 * 8.0 + 8.0, 30.0 * 16.0 + 8.0, 4.0, 8.0, 16.0), (100, 30));
        assert_eq!(grid_for(1.0, 1.0, 4.0, 8.0, 16.0), (2, 1));
    }
}
