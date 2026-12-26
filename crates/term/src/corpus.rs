//! Shared ANSI benchmark stream and native rendering fixtures. The stream contains no queries
//! and may end mid-sequence. Update MIXED_ANSI_10MB_SHA256 whenever generation changes.
//!
//! Apply selection after feeding a fresh terminal. Expectations use resolved frame values with
//! the default palette. Joined emoji still occupy separate wide cells.

use std::io::Write;

use crate::frame::{BOLD, DIM, ITALIC, LEADING_WIDE_SPACER, SELECTED, UNDERLINE, WIDE, WIDE_SPACER};

pub const MIXED_ANSI_SEED: u64 = 0x524f_4b41_4e5f_5032;

pub const MIXED_ANSI_10MB_SHA256: &str = "329002cf1efe8f9db47ecdf5c3d3e66aed178c79f63a7b9da22cad52cbb2edfc";

const WORDS: [&str; 16] = [
    "the",
    "terminal",
    "rokan",
    "frame",
    "cargo",
    "build",
    "release",
    "error:",
    "warning",
    "src/main.rs",
    "fn",
    "let",
    "0x1f",
    "42",
    "ok",
    "done",
];

const WIDE_TEXT: [&str; 6] = ["中文", "漢字", "日本語", "한국어", "全角", "终端"];

const COMBINING: [&str; 5] = ["e\u{301}", "a\u{308}", "n\u{303}", "o\u{302}\u{323}", "中\u{301}"];

const EMOJI: [&str; 5] = ["👨\u{200d}👩\u{200d}👧", "🏳\u{fe0f}\u{200d}🌈", "👩\u{200d}💻", "🧑\u{200d}🤝\u{200d}🧑", "🙂"];

const LIGATURES: [&str; 4] = [" -> ", " => ", " != ", " === "];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len() as u64) as usize]
    }
}

pub fn mixed_ansi(seed: u64, len: usize) -> Vec<u8> {
    let mut rng = Rng(seed);
    let mut out = Vec::with_capacity(len + 64);
    let mut alt = false;
    while out.len() < len {
        let _ = match rng.below(1000) {
            0..600 => write!(out, "{} ", rng.pick(&WORDS)),
            600..660 => write!(out, "\r\n"),
            660..700 => {
                let layer = if rng.below(2) == 0 { 38 } else { 48 };
                let (r, g, b) = (rng.below(256), rng.below(256), rng.below(256));
                write!(out, "\x1b[{layer};2;{r};{g};{b}m")
            }
            700..730 => {
                let layer = if rng.below(2) == 0 { 38 } else { 48 };
                write!(out, "\x1b[{layer};5;{}m", rng.below(256))
            }
            730..770 => write!(out, "\x1b[{}m", rng.pick(&["0", "1", "3", "4", "22", "23", "24"])),
            770..820 => write!(out, "{}", rng.pick(&WIDE_TEXT)),
            820..850 => write!(out, "{}", rng.pick(&COMBINING)),
            850..865 => write!(out, "{}", rng.pick(&EMOJI)),
            865..905 => write!(out, "{}", rng.pick(&LIGATURES)),
            905..945 => match rng.below(5) {
                0 => write!(out, "\x1b[{};{}H", rng.below(60) + 1, rng.below(200) + 1),
                n => write!(out, "\x1b[{}{}", rng.below(8) + 1, ["A", "B", "C", "D"][n as usize - 1]),
            },
            945..950 => {
                let top = rng.below(20) + 1;
                let bottom = top + rng.below(20) + 1;
                write!(out, "\x1b[{top};{bottom}r\x1b[{bottom};1H\n\n\n\x1b[r")
            }
            950..970 => write!(out, "\x1b[K"),
            970..972 => write!(out, "\x1b[2J\x1b[H"),
            972..973 => {
                alt = !alt;
                write!(out, "\x1b[?1049{}", if alt { "h" } else { "l" })
            }
            _ => write!(out, "\x1b]8;;https://example.com/{}\x1b\\link\x1b]8;;\x1b\\", rng.below(1000)),
        };
    }
    out.truncate(len);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpectCell {
    pub col: u16,
    pub row: u16,
    pub ch: char,
    pub zerowidth: &'static str,
    pub fg: u32,
    pub bg: u32,
    pub flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fixture {
    pub name: &'static str,
    pub cols: u16,
    pub rows: u16,
    pub input: &'static [u8],
    pub selection: Option<((u16, u16), (u16, u16))>,
    pub expect_cells: &'static [ExpectCell],
    pub expect_cursor: (u16, u16, u8),
}

const FG: u32 = 0xd8_d8_d8;

const BG: u32 = 0x18_18_18;

const fn cell(col: u16, row: u16, ch: char, zerowidth: &'static str, fg: u32, bg: u32, flags: u32) -> ExpectCell {
    ExpectCell {
        col,
        row,
        ch,
        zerowidth,
        fg,
        bg,
        flags,
    }
}

const fn plain(col: u16, row: u16, ch: char) -> ExpectCell {
    cell(col, row, ch, "", FG, BG, 0)
}

const fn flagged(col: u16, row: u16, ch: char, flags: u32) -> ExpectCell {
    cell(col, row, ch, "", FG, BG, flags)
}

const WIDE_CELLS: &[ExpectCell] = &[
    plain(2, 0, 'c'),
    flagged(3, 0, '中', WIDE),
    flagged(4, 0, ' ', WIDE_SPACER),
    flagged(5, 0, ' ', LEADING_WIDE_SPACER),
    flagged(0, 1, '文', WIDE),
    flagged(1, 1, ' ', WIDE_SPACER),
    flagged(2, 1, '字', WIDE),
    flagged(3, 1, ' ', WIDE_SPACER),
    plain(4, 1, ' '),
];

const COMBINING_CELLS: &[ExpectCell] = &[
    cell(0, 0, 'e', "\u{301}", FG, BG, 0),
    cell(1, 0, 'a', "\u{308}\u{323}", FG, BG, 0),
    plain(2, 0, 'x'),
    cell(3, 0, '中', "\u{301}", FG, BG, WIDE),
    flagged(4, 0, ' ', WIDE_SPACER),
];

const ZWJ_CELLS: &[ExpectCell] = &[
    cell(0, 0, '👨', "\u{200d}", FG, BG, WIDE),
    flagged(1, 0, ' ', WIDE_SPACER),
    cell(2, 0, '👩', "\u{200d}", FG, BG, WIDE),
    flagged(3, 0, ' ', WIDE_SPACER),
    flagged(4, 0, '👧', WIDE),
    flagged(5, 0, ' ', WIDE_SPACER),
    plain(6, 0, ' '),
    cell(0, 1, '🏳', "\u{fe0f}\u{200d}", FG, BG, 0),
    flagged(1, 1, '🌈', WIDE),
    flagged(2, 1, ' ', WIDE_SPACER),
    plain(3, 1, '!'),
];

const COLOR_CELLS: &[ExpectCell] = &[
    cell(0, 0, 'A', "", 0x01_02_03, 0xfa_80_00, 0),
    cell(1, 0, 'B', "", 0xff_00_00, 0x00_00_ff, 0),
    flagged(2, 0, 'C', BOLD | ITALIC | UNDERLINE),
    cell(3, 0, 'D', "", BG, FG, 0),
    cell(4, 0, 'E', "", 0x8e_8e_8e, BG, DIM),
];

const BEAM_CELLS: &[ExpectCell] = &[plain(3, 1, ' ')];

const CURSOR_CELLS: &[ExpectCell] = &[plain(0, 0, 'a'), plain(1, 0, 'b'), plain(2, 0, ' ')];

const SELECTION_CELLS: &[ExpectCell] = &[
    plain(0, 0, 'a'),
    flagged(1, 0, 'b', SELECTED),
    flagged(2, 0, '中', WIDE | SELECTED),
    flagged(3, 0, ' ', WIDE_SPACER | SELECTED),
    plain(4, 0, 'c'),
    plain(0, 1, 'l'),
    plain(4, 1, '2'),
];

const LIGATURE_CELLS: &[ExpectCell] = &[
    plain(0, 0, 'a'),
    plain(1, 0, '-'),
    plain(2, 0, '>'),
    plain(3, 0, 'b'),
    plain(4, 0, '='),
    plain(5, 0, '>'),
    plain(6, 0, 'c'),
    plain(7, 0, '!'),
    plain(8, 0, '='),
    plain(9, 0, 'd'),
    plain(10, 0, '='),
    plain(11, 0, '='),
    plain(12, 0, '='),
    plain(13, 0, 'e'),
    plain(14, 0, ' '),
];

pub fn fixtures() -> Vec<Fixture> {
    let fixture = |name, cols, rows, input: &'static str, selection, expect_cells, expect_cursor| Fixture {
        name,
        cols,
        rows,
        input: input.as_bytes(),
        selection,
        expect_cells,
        expect_cursor,
    };
    vec![
        fixture("wide_chars", 6, 3, "abc中文字", None, WIDE_CELLS, (4, 1, 1)),
        fixture("combining", 8, 2, "e\u{301}a\u{308}\u{323}x中\u{301}", None, COMBINING_CELLS, (5, 0, 1)),
        fixture("zwj_emoji", 10, 2, "👨\u{200d}👩\u{200d}👧\r\n🏳\u{fe0f}\u{200d}🌈!", None, ZWJ_CELLS, (4, 1, 1)),
        fixture(
            "true_color",
            8,
            2,
            "\x1b[38;2;1;2;3;48;2;250;128;0mA\x1b[0m\x1b[38;5;196;48;5;21mB\x1b[0m\x1b[1;3;4mC\x1b[0m\x1b[7mD\x1b[0m\x1b[2mE",
            None,
            COLOR_CELLS,
            (5, 0, 1),
        ),
        fixture("cursor_beam", 10, 3, "\x1b[2;4H\x1b[5 q", None, BEAM_CELLS, (3, 1, 3)),
        fixture("cursor_underline", 10, 3, "ab\x1b[4 q", None, CURSOR_CELLS, (2, 0, 2)),
        fixture("cursor_hidden", 10, 3, "ab\x1b[?25l", None, CURSOR_CELLS, (0, 0, 0)),
        fixture("selection", 8, 2, "ab中cd\r\nline2", Some(((1, 0), (2, 0))), SELECTION_CELLS, (5, 1, 1)),
        fixture("ligatures", 16, 1, "a->b=>c!=d===e", None, LIGATURE_CELLS, (14, 0, 1)),
    ]
}
