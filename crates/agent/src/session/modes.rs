//! Track replay state without a grid. Match rokan-term's term/mod.rs and rokan-vte's ansi.rs,
//! including 1049 as the only alternate-screen switch.
//!
//! History includes entry into the alternate screen but omits its output. Before recording the
//! exit, reproduce mode changes relative to the resized history state while still on the
//! alternate screen. The entry offset counts all output and points just past the entering
//! sequence.
//!
//! Checkpoint only in parser ground state with no pending wrap. Prefer a line feed after one
//! spacing interval, allow a mid-line checkpoint after two. A resize at the same offset updates
//! the checkpoint. Retain the last checkpoint for spacing even when it is too old to replay.
//! Without an in-range checkpoint (e.g. a long OSC), host.rs restores modes without history.
//!
//! Apply homing modes before restoring columns. Use CR and CUF because CSI G can also move the
//! row under origin mode. Keep preamble SGR within the parser's parameter limit.
//!
//! Without cursor rows, replay restores current and saved cursors on the top row. In origin
//! mode an alternate checkpoint can place the main cursor at the alternate region's top.
//! Saved pending wrap cannot be restored. Resize clamps columns without reflow. Custom tabs,
//! REP's previous character, cursor style, alternate scroll, urgency hints and keyboard mode
//! stacks are untracked.

use std::collections::VecDeque;
use std::iter;
use std::mem;

use unicode_width::UnicodeWidthChar;
use vte::{Params, Parser, Perform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    Named(u8),
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pen {
    foreground: Option<Color>,
    background: Option<Color>,
    underline_color: Option<Color>,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: u8,
    inverse: bool,
    hidden: bool,
    strike: bool,
}

impl Pen {
    fn sgr(&self) -> Vec<u8> {
        let mut codes = vec!["0".to_owned()];
        for (on, code) in [(self.bold, "1"), (self.dim, "2"), (self.italic, "3")] {
            if on {
                codes.push(code.to_owned());
            }
        }
        match self.underline {
            0 => {}
            1 => codes.push("4".to_owned()),
            style => codes.push(format!("4:{style}")),
        }
        for (on, code) in [(self.inverse, "7"), (self.hidden, "8"), (self.strike, "9")] {
            if on {
                codes.push(code.to_owned());
            }
        }
        for (color, base) in [(self.foreground, 30), (self.background, 40), (self.underline_color, 50)] {
            codes.extend(color.map(|color| match color {
                Color::Named(index) if index < 8 => (base + u16::from(index)).to_string(),
                Color::Named(index) => (base + 52 + u16::from(index)).to_string(),
                Color::Indexed(index) => format!("{};5;{index}", base + 8),
                Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
            }));
        }
        format!("\x1b[{}m", codes.join(";")).into_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    pen: Pen,
    charsets: [u8; 4],
    column: u16,
    pending: bool,
}

impl Default for Cursor {
    fn default() -> Cursor {
        Cursor {
            pen: Pen::default(),
            charsets: [b'B'; 4],
            column: 0,
            pending: false,
        }
    }
}

impl Cursor {
    fn steer(&mut self, to: &Cursor, column: bool, out: &mut Vec<u8>) {
        for (slot, (&set, &was)) in to.charsets.iter().zip(&self.charsets).enumerate() {
            if set != was {
                out.extend_from_slice(&[0x1b, b"()*+"[slot], set]);
            }
        }
        if to.pen != self.pen {
            out.extend_from_slice(&to.pen.sgr());
        }
        self.pen = to.pen;
        self.charsets = to.charsets;
        if column && to.column != self.column {
            out.push(b'\r');
            if to.column > 0 {
                out.extend_from_slice(format!("\x1b[{}C", to.column).as_bytes());
            }
            self.column = to.column;
            self.pending = false;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    alternate: bool,
    cursor_keys: bool,
    keypad: bool,
    mouse: Option<u16>,
    encoding: Option<u16>,
    paste: bool,
    focus: bool,
    hidden: bool,
    insert: bool,
    newline: bool,
    region: Option<(u16, u16)>,
    origin: bool,
    nowrap: bool,
    shifted: bool,
    cursor: Cursor,
    saved: Cursor,
    other: Cursor,
    other_saved: Cursor,
    cols: u16,
    rows: u16,
}

impl Modes {
    pub fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    pub fn preamble(&self) -> Vec<u8> {
        let mut out = Modes::default().switches(self);
        let mut at = Cursor::default();
        if self.alternate {
            at.steer(&self.other, true, &mut out);
            out.extend_from_slice(b"\x1b[?1049h");
            if self.saved != Cursor::default() {
                at.steer(&self.saved, true, &mut out);
                out.extend_from_slice(b"\x1b7");
            }
        } else {
            let mut saved = Cursor::default();
            if self.other_saved != Cursor::default() {
                at.steer(&self.other_saved, true, &mut out);
                out.extend_from_slice(b"\x1b[?1049h\x1b7\x1b[?1049l");
                saved = at;
            }
            if self.saved != saved {
                at.steer(&self.saved, true, &mut out);
                out.extend_from_slice(b"\x1b7");
            }
        }
        at.steer(&self.cursor, true, &mut out);
        out
    }

    pub fn transition(&self, to: &Modes) -> Vec<u8> {
        let mut out = self.switches(to);
        let mut at = self.cursor;
        if self.region != to.region || !self.origin && to.origin {
            at.column = 0;
            at.pending = false;
        }
        if self.saved != to.saved {
            at.steer(&to.saved, true, &mut out);
            out.extend_from_slice(b"\x1b7");
        }
        at.steer(&to.cursor, true, &mut out);
        out
    }

    fn switches(&self, to: &Modes) -> Vec<u8> {
        let mut out = Vec::new();
        let private = |out: &mut Vec<u8>, mode: u16, on: bool| out.extend_from_slice(format!("\x1b[?{mode}{}", if on { 'h' } else { 'l' }).as_bytes());
        for (from, to, mode) in [
            (self.origin, to.origin, 6),
            (!self.nowrap, !to.nowrap, 7),
            (self.cursor_keys, to.cursor_keys, 1),
        ] {
            if from != to {
                private(&mut out, mode, to);
            }
        }
        for (from, to) in [(self.mouse, to.mouse), (self.encoding, to.encoding)] {
            if from != to {
                if let Some(mode) = from {
                    private(&mut out, mode, false);
                }
                if let Some(mode) = to {
                    private(&mut out, mode, true);
                }
            }
        }
        for (from, to, mode) in [(self.paste, to.paste, 2004), (self.focus, to.focus, 1004), (!self.hidden, !to.hidden, 25)] {
            if from != to {
                private(&mut out, mode, to);
            }
        }
        for (from, to, mode) in [(self.insert, to.insert, 4), (self.newline, to.newline, 20)] {
            if from != to {
                out.extend_from_slice(format!("\x1b[{mode}{}", if to { 'h' } else { 'l' }).as_bytes());
            }
        }
        if self.region != to.region {
            match to.region {
                Some((top, 0)) => out.extend_from_slice(format!("\x1b[{top}r").as_bytes()),
                Some((top, bottom)) => out.extend_from_slice(format!("\x1b[{top};{bottom}r").as_bytes()),
                None => out.extend_from_slice(b"\x1b[r"),
            }
        }
        if self.keypad != to.keypad {
            out.extend_from_slice(if to.keypad { b"\x1b=" } else { b"\x1b>" });
        }
        if self.shifted != to.shifted {
            out.push(if to.shifted { 0x0e } else { 0x0f });
        }
        out
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.region = None;
        for cursor in [&mut self.cursor, &mut self.saved, &mut self.other, &mut self.other_saved] {
            cursor.column = cursor.column.min(cols.saturating_sub(1));
        }
    }

    fn goto(&mut self, column: u32) {
        self.cursor.column = column.min(u32::from(self.cols.saturating_sub(1))) as u16;
        self.cursor.pending = false;
    }

    fn region(&mut self, top: u16, bottom: u16) {
        let last = if bottom == 0 { self.rows } else { bottom };
        if top >= last {
            return;
        }
        self.region = ((top, bottom) != (1, 0)).then_some((top, bottom));
        self.goto(0);
    }

    fn tab(&mut self) {
        if self.cursor.pending {
            if !self.nowrap {
                self.goto(0);
            }
            return;
        }
        self.forward_tabs(1);
    }

    fn forward_tabs(&mut self, count: u16) {
        let last = self.cols.saturating_sub(1);
        for _ in 0..count {
            if self.cursor.column >= last {
                break;
            }
            self.cursor.column = ((self.cursor.column / 8).saturating_add(1).saturating_mul(8)).min(last);
        }
    }

    fn backward_tabs(&mut self, count: u16) {
        for _ in 0..count {
            if self.cursor.column == 0 {
                break;
            }
            self.cursor.column = (self.cursor.column - 1) / 8 * 8;
        }
    }

    fn private(&mut self, mode: u16, on: bool) {
        match mode {
            1 => self.cursor_keys = on,
            3 => self.region(1, 0),
            6 => {
                self.origin = on;
                if on {
                    self.goto(0);
                }
            }
            7 => self.nowrap = !on,
            25 => self.hidden = !on,
            1000 | 1002 | 1003 if on => self.mouse = Some(mode),
            1000 | 1002 | 1003 if self.mouse == Some(mode) => self.mouse = None,
            1004 => self.focus = on,
            1005 | 1006 if on => self.encoding = Some(mode),
            1005 | 1006 if self.encoding == Some(mode) => self.encoding = None,
            1049 if on && !self.alternate => {
                self.saved = mem::replace(&mut self.other_saved, self.cursor);
                self.other = self.cursor;
                self.alternate = true;
            }
            1049 if !on && self.alternate => {
                mem::swap(&mut self.cursor, &mut self.other);
                mem::swap(&mut self.saved, &mut self.other_saved);
                self.other = Cursor::default();
                self.alternate = false;
            }
            2004 => self.paste = on,
            _ => {}
        }
    }

    fn sgr(&mut self, params: &Params) {
        let pen = &mut self.cursor.pen;
        if params.is_empty() {
            *pen = Pen::default();
            return;
        }
        let mut params = params.iter();
        while let Some(param) = params.next() {
            match param {
                [0] => *pen = Pen::default(),
                [1] => pen.bold = true,
                [2] => pen.dim = true,
                [3] => pen.italic = true,
                [4, 0] => pen.underline = 0,
                [4, style @ 2..=5] => pen.underline = *style as u8,
                [4, ..] => pen.underline = 1,
                [7] => pen.inverse = true,
                [8] => pen.hidden = true,
                [9] => pen.strike = true,
                [21] => pen.bold = false,
                [22] => (pen.bold, pen.dim) = (false, false),
                [23] => pen.italic = false,
                [24] => pen.underline = 0,
                [27] => pen.inverse = false,
                [28] => pen.hidden = false,
                [29] => pen.strike = false,
                [code @ 30..=37] => pen.foreground = Some(Color::Named((code - 30) as u8)),
                [39] => pen.foreground = None,
                [code @ 40..=47] => pen.background = Some(Color::Named((code - 40) as u8)),
                [49] => pen.background = None,
                [59] => pen.underline_color = None,
                [code @ 90..=97] => pen.foreground = Some(Color::Named((code - 82) as u8)),
                [code @ 100..=107] => pen.background = Some(Color::Named((code - 92) as u8)),
                [code @ (38 | 48 | 58), rest @ ..] => {
                    let color = match rest {
                        [] => color(&mut params.by_ref().map(|param| param[0])),
                        [kind, values @ ..] => {
                            let values = if rest.len() > 4 { values.get(1..).unwrap_or_default() } else { values };
                            color(&mut iter::once(*kind).chain(values.iter().copied()))
                        }
                    };
                    if let Some(color) = color {
                        match code {
                            38 => pen.foreground = Some(color),
                            48 => pen.background = Some(color),
                            _ => pen.underline_color = Some(color),
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn color(values: &mut dyn Iterator<Item = u16>) -> Option<Color> {
    let byte = |value: Option<u16>| u8::try_from(value?).ok();
    match values.next() {
        Some(2) => {
            let r = byte(values.next())?;
            let g = byte(values.next())?;
            let b = byte(values.next())?;
            Some(Color::Rgb(r, g, b))
        }
        Some(5) => byte(values.next()).map(Color::Indexed),
        _ => None,
    }
}

impl Perform for Modes {
    fn print(&mut self, c: char) {
        let width = match c.width() {
            Some(width @ (1 | 2)) => width as u16,
            _ => return,
        };
        let cols = self.cols;
        if cols == 0 {
            return;
        }
        let wrap = !self.nowrap;
        let cursor = &mut self.cursor;
        if cursor.pending && wrap {
            cursor.column = 0;
            cursor.pending = false;
        }
        if width == 2 && cursor.column + 1 >= cols {
            if !wrap {
                cursor.pending = true;
                return;
            }
            cursor.column = 0;
            cursor.pending = false;
        }
        let end = cursor.column.saturating_add(width - 1);
        if end + 1 < cols {
            cursor.column = end + 1;
        } else {
            cursor.column = end.min(cols - 1);
            cursor.pending = true;
        }
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\t' => self.tab(),
            0x08 if self.cursor.column > 0 => {
                self.cursor.column -= 1;
                self.cursor.pending = false;
            }
            b'\r' => self.goto(0),
            0x0e => self.shifted = true,
            0x0f => self.shifted = false,
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let param = |index: usize| params.iter().nth(index).map_or(0, |param| param[0]);
        let or = |index: usize, default: u16| match param(index) {
            0 => default,
            value => value,
        };
        let column = u32::from(self.cursor.column);
        match (intermediates, action) {
            ([], 'G' | '`') => self.goto(u32::from(or(0, 1)) - 1),
            ([], 'H' | 'f') => self.goto(u32::from(or(1, 1)) - 1),
            ([], 'A' | 'B' | 'e' | 'd') => self.goto(column),
            ([], 'E' | 'F') => self.goto(0),
            ([], 'C' | 'a') => self.goto(column + u32::from(or(0, 1))),
            ([], 'D') => self.goto(column.saturating_sub(u32::from(or(0, 1)))),
            ([], 'I') => self.forward_tabs(or(0, 1)),
            ([], 'Z') => self.backward_tabs(or(0, 1)),
            ([], 'h' | 'l') => {
                for param in params.iter() {
                    match param[0] {
                        4 => self.insert = action == 'h',
                        20 => self.newline = action == 'h',
                        _ => {}
                    }
                }
            }
            ([b'?'], 'h' | 'l') => {
                for param in params.iter() {
                    self.private(param[0], action == 'h');
                }
            }
            ([], 'm') => self.sgr(params),
            ([], 's') => self.saved = self.cursor,
            ([], 'u') => self.cursor = self.saved,
            ([], 'r') => self.region(or(0, 1), param(1)),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if ignore {
            return;
        }
        match (intermediates, byte) {
            ([], b'=') => self.keypad = true,
            ([], b'>') => self.keypad = false,
            ([], b'c') => {
                *self = Modes {
                    cols: self.cols,
                    rows: self.rows,
                    ..Modes::default()
                }
            }
            ([], b'E') => self.goto(0),
            ([], b'7') => self.saved = self.cursor,
            ([], b'8') => self.cursor = self.saved,
            ([slot @ (b'(' | b')' | b'*' | b'+')], set @ (b'B' | b'0')) => self.cursor.charsets[usize::from(slot - b'(')] = set,
            _ => {}
        }
    }
}

pub struct Tracker {
    parser: Parser,
    modes: Modes,
    spacing: u64,
    offset: u64,
    checkpoints: VecDeque<(u64, Modes)>,
}

impl Tracker {
    pub fn new(spacing: u64) -> Tracker {
        Tracker {
            parser: Parser::new(),
            modes: Modes::default(),
            spacing,
            offset: 0,
            checkpoints: VecDeque::from([(0, Modes::default())]),
        }
    }

    pub fn modes(&self) -> &Modes {
        &self.modes
    }

    pub fn checkpoints(&self) -> impl Iterator<Item = (u64, &Modes)> {
        self.checkpoints.iter().map(|(offset, modes)| (*offset, modes))
    }

    pub fn feed(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            bytes = &bytes[self.step(bytes, false)..];
        }
    }

    fn main(&mut self, bytes: &[u8]) -> usize {
        let mut taken = 0;
        while taken < bytes.len() && !self.modes.alternate {
            taken += self.step(&bytes[taken..], true);
        }
        taken
    }

    fn step(&mut self, bytes: &[u8], entering: bool) -> usize {
        let last = self.checkpoints.back().map_or(0, |(offset, _)| *offset);
        let due = last.saturating_add(self.spacing).saturating_sub(self.offset);
        let late = last.saturating_add(self.spacing.saturating_mul(2)).saturating_sub(self.offset);
        let length = bytes.len() as u64;
        let taken = if due > 0 {
            length.min(due)
        } else if late > 0 {
            match bytes.iter().position(|&byte| byte == b'\n') {
                Some(at) if (at as u64) < late => at as u64 + 1,
                _ => length.min(late),
            }
        } else {
            1
        };
        let chunk = &bytes[..taken as usize];
        let chunk = match entering {
            true => {
                let mut watch = Watch {
                    before: self.modes.alternate,
                    modes: &mut self.modes,
                    left: None,
                };
                &chunk[..self.parser.advance_until_terminated(&mut watch, chunk)]
            }
            false => {
                self.parser.advance(&mut self.modes, chunk);
                chunk
            }
        };
        self.offset = self.offset.saturating_add(chunk.len() as u64);
        let lined = chunk.ends_with(b"\n") || late == 0;
        if due == 0 && lined && !self.modes.cursor.pending && self.parser.is_ground() {
            self.checkpoints.push_back((self.offset, self.modes.clone()));
        }
        chunk.len()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.modes.resize(cols, rows);
        if let Some((offset, modes)) = self.checkpoints.back_mut()
            && *offset == self.offset
        {
            *modes = self.modes.clone();
        }
    }

    pub fn prune(&mut self, start: u64) {
        while self.checkpoints.len() > 1 && self.checkpoints.front().is_some_and(|(offset, _)| *offset < start) {
            self.checkpoints.pop_front();
        }
    }

    pub fn replay(&self, start: u64) -> Option<(u64, &Modes)> {
        self.checkpoints
            .iter()
            .find(|(offset, _)| *offset >= start)
            .map(|(offset, modes)| (*offset, modes))
    }
}

pub struct Screen {
    tracker: Tracker,
    parser: Parser,
    modes: Modes,
    offset: u64,
    entry: Option<(u64, Modes)>,
}

impl Screen {
    pub fn new(spacing: u64) -> Screen {
        Screen {
            tracker: Tracker::new(spacing),
            parser: Parser::new(),
            modes: Modes::default(),
            offset: 0,
            entry: None,
        }
    }

    pub fn tracker(&self) -> &Tracker {
        &self.tracker
    }

    pub fn modes(&self) -> &Modes {
        match self.entry {
            Some(_) => &self.modes,
            None => self.tracker.modes(),
        }
    }

    pub fn entry(&self) -> Option<&(u64, Modes)> {
        self.entry.as_ref()
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.tracker.resize(cols, rows);
        self.modes.resize(cols, rows);
    }

    pub fn prune(&mut self, start: u64) {
        self.tracker.prune(start);
    }

    pub fn feed(&mut self, mut bytes: &[u8], main: &mut impl FnMut(&[u8])) {
        while !bytes.is_empty() {
            let taken = match self.entry {
                None => {
                    let taken = self.tracker.main(bytes);
                    main(&bytes[..taken]);
                    if self.tracker.modes.alternate {
                        self.modes = self.tracker.modes.clone();
                        self.entry = Some((self.offset.saturating_add(taken as u64), self.modes.clone()));
                    }
                    taken
                }
                Some(_) => {
                    let mut watch = Watch {
                        modes: &mut self.modes,
                        before: true,
                        left: None,
                    };
                    let taken = self.parser.advance_until_terminated(&mut watch, bytes);
                    let left = watch.left;
                    if !self.modes.alternate
                        && let (Some(_), Some((sequence, prior))) = (self.entry.take(), left)
                    {
                        let left = [self.tracker.modes.transition(&prior), sequence].concat();
                        main(&left);
                        self.tracker.feed(&left);
                    }
                    taken
                }
            };
            self.offset = self.offset.saturating_add(taken as u64);
            bytes = &bytes[taken..];
        }
    }
}

struct Watch<'a> {
    modes: &'a mut Modes,
    before: bool,
    left: Option<(Vec<u8>, Modes)>,
}

impl Perform for Watch<'_> {
    fn terminated(&self) -> bool {
        self.modes.alternate != self.before
    }

    fn print(&mut self, c: char) {
        self.modes.print(c);
    }

    fn execute(&mut self, byte: u8) {
        self.modes.execute(byte);
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        let prior = (self.modes.alternate && intermediates == b"?" && action == 'l').then(|| self.modes.clone());
        self.modes.csi_dispatch(params, intermediates, ignore, action);
        if let Some(prior) = prior
            && !self.modes.alternate
        {
            let modes: Vec<String> = params.iter().map(|param| param[0].to_string()).collect();
            self.left = Some((format!("\x1b[?{}l", modes.join(";")).into_bytes(), prior));
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        let prior = (self.modes.alternate && byte == b'c').then(|| self.modes.clone());
        self.modes.esc_dispatch(intermediates, ignore, byte);
        if let Some(prior) = prior
            && !self.modes.alternate
        {
            self.left = Some((b"\x1bc".to_vec(), prior));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker80(spacing: u64) -> Tracker {
        let mut tracker = Tracker::new(spacing);
        tracker.resize(80, 24);
        tracker
    }

    fn tracked(bytes: &[u8]) -> Modes {
        let mut tracker = tracker80(u64::MAX);
        tracker.feed(bytes);
        tracker.modes().clone()
    }

    fn text(bytes: Vec<u8>) -> String {
        String::from_utf8(bytes).unwrap()
    }

    fn offsets(tracker: &Tracker) -> Vec<u64> {
        tracker.checkpoints().map(|(offset, _)| offset).collect()
    }

    fn sized() -> Screen {
        let mut screen = Screen::new(u64::MAX);
        screen.resize(80, 24);
        screen
    }

    fn split(screen: &mut Screen, bytes: &[u8]) -> Vec<u8> {
        let mut main = Vec::new();
        screen.feed(bytes, &mut |part| main.extend_from_slice(part));
        main
    }

    #[test]
    fn output_reaches_main_in_whole_runs_between_screen_switches() {
        let run = b"\x1b[31mred\x1b[0m \x1b]0;title\x07 \x1b[1;4mbold\x1b[m \xe7\x95\x8c\r\n".repeat(50);
        let mut screen = sized();
        let mut parts = Vec::new();
        screen.feed(&run, &mut |part| parts.push(part.to_vec()));
        assert_eq!(parts.len(), 1);
        assert!(parts[0] == run);

        let stream = [&run[..], b"\x1b[?1049h", &run, b"\x1b[?1049l", &run].concat();
        let mut screen = sized();
        let mut parts = Vec::new();
        screen.feed(&stream, &mut |part| parts.push(part.to_vec()));
        assert_eq!(parts.len(), 3);
        assert!(parts[0] == [&run[..], b"\x1b[?1049h"].concat());
        assert!(parts[1].ends_with(b"\x1b[?1049l"));
        assert!(parts[2] == run);
    }

    #[test]
    fn a_preamble_reproduces_every_tracked_mode() {
        assert_eq!(tracked(b"plain\r\n").preamble(), b"");
        let modes = tracked(
            b"\x1b[?1049h\x1b[?1h\x1b=\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1004h\x1b[?25l\x1b[4h\x1b[20h\x1b[3;20r\x1b[?6h\x1b[?7l\x1b(0\x1b)0\x0e\x1b[1;38:2::1:2:3m\x1b[4mab",
        );
        assert_eq!(
            text(modes.preamble()),
            "\x1b[?6h\x1b[?7l\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1004h\x1b[?25l\x1b[4h\x1b[20h\x1b[3;20r\x1b=\x0e\x1b[?1049h\x1b(0\x1b)0\x1b[0;1;4;38;2;1;2;3m\r\x1b[2C"
        );
        assert_eq!(tracked(&modes.preamble()), modes);
        for bytes in [
            &b"\x1b[?1000h\x1b[?1005h"[..],
            b"\x1b[?1003h\x1b[5r",
            b"\x1b)0\x1b*0",
            b"\x1b[?1000h\x1b[?1003h\x1b[?1000l",
        ] {
            let modes = tracked(bytes);
            assert_ne!(modes.preamble(), b"");
            assert_eq!(tracked(&modes.preamble()), modes);
        }
        assert_eq!(
            tracked(b"\x1b[?9h\x1b[?1015h\x1b[?47h\x1b[?1047h\x1b[?1048h\x1b[!p\x1b)A\x1b(<").preamble(),
            b""
        );
    }

    #[test]
    fn a_transition_sets_and_clears_only_what_differs() {
        let from_bytes = b"\x1b[?2004h\x1b[5;9r\x1b[?1000h\x1b[31m\x1b=\x1b(0";
        let from = tracked(from_bytes);
        let to = tracked(b"\x1b[?1002h\x1b[?1004h\x1b[?1h");
        assert_eq!(
            text(from.transition(&to)),
            "\x1b[?1h\x1b[?1000l\x1b[?1002h\x1b[?2004l\x1b[?1004h\x1b[r\x1b>\x1b(B\x1b[0m"
        );
        assert_eq!(to.transition(&to), b"");
        assert_eq!(from.transition(&from), b"");
        let mut both = from_bytes.to_vec();
        both.extend(from.transition(&to));
        assert_eq!(tracked(&both), to);
        let mut back = b"\x1b[?1002h\x1b[?1004h\x1b[?1h".to_vec();
        back.extend(to.transition(&from));
        assert_eq!(tracked(&back).preamble(), from.preamble());
    }

    #[test]
    fn sgr_is_kept_as_its_result() {
        let history: String = (0..40).map(|index| format!("\x1b[{}m\x1b[49m", 41 + index % 7)).collect();
        let modes = tracked(format!("\x1b[1;44m{history}\x1b[38;5;208;4:3m\x1b[48:2::9:8:7m\x1b[22;2;7;27m\x1b[58;2;1;2;3m").as_bytes());
        assert_eq!(text(modes.preamble()), "\x1b[0;2;4:3;38;5;208;48;2;9;8;7;58;2;1;2;3m");

        let mut every = String::new();
        for _ in 0..10 {
            every.push_str("\x1b[1m\x1b[2m\x1b[3m\x1b[4:3m\x1b[5m\x1b[7m\x1b[8m\x1b[9m\x1b[53m");
            every.push_str("\x1b[38;2;255;255;255m\x1b[48:2::255:255:255m\x1b[58;2;255;255;255m");
        }
        let modes = tracked(every.as_bytes());
        let preamble = text(modes.preamble());
        let parameters = preamble.strip_prefix("\x1b[").unwrap().strip_suffix('m').unwrap();
        assert!(parameters.split([';', ':']).count() <= 32, "{preamble:?}");
        assert_eq!(tracked(preamble.as_bytes()), modes);
        assert_eq!(parameters, "0;1;2;3;4:3;7;8;9;38;2;255;255;255;48;2;255;255;255;58;2;255;255;255");
    }

    #[test]
    fn the_saved_cursor_keeps_its_pen_and_charsets() {
        let modes = tracked(b"\x1b[31m\x1b(0\x1b[?1049h\x1b[1m\x1b(B");
        assert_eq!(text(modes.preamble()), "\x1b(0\x1b[0;31m\x1b[?1049h\x1b(B\x1b[0;1;31m");
        assert_eq!(tracked(&modes.preamble()), modes);
        assert_eq!(
            tracked(b"\x1b[31m\x1b(0\x1b[?1049h\x1b[1m\x1b(B\x1b[?1049l").preamble(),
            b"\x1b(0\x1b[0;31m\x1b7"
        );
        assert_eq!(tracked(b"\x1b[32m\x1b7\x1b[m\x1b8").preamble(), b"\x1b[0;32m\x1b7");
        assert_eq!(tracked(b"\x1b[33m\x1b[s\x1b[m\x1b(0\x1b[u").preamble(), b"\x1b[0;33m\x1b7");
        assert_eq!(tracked(b"\x1b[34m\x1b[?1048h\x1b[m\x1b[?1048l").preamble(), b"");
        let modes = tracked(b"\x1b[31m\x1b[?1049h\x1b[32m\x1b7\x1b[?1049l\x1b[?1049h");
        assert_eq!(text(modes.preamble()), "\x1b[0;31m\x1b[?1049h\x1b[0;32m\x1b7\x1b[0;31m");
        assert_eq!(tracked(&modes.preamble()), modes);
        let modes = tracked(b"\x1b[10G\x1b7\r");
        assert_eq!(text(modes.preamble()), "\r\x1b[9C\x1b7\r");
        assert_eq!(tracked(&modes.preamble()), modes);
        assert_eq!(tracked(b"abc\x1b7\x1b[35m\rx").cursor.column, 1);
        assert_eq!(tracked(b"abc\x1b7\x1b[35m\rx\x1b8").cursor.column, 3);
    }

    #[test]
    fn a_reset_returns_to_the_defaults() {
        let busy = b"\x1b[?1h\x1b=\x1b[?1000h\x1b[?1006h\x1b[?2004h\x1b[?1004h\x1b[?25l\x1b[4h\x1b[3;20r\x1b[?6h\x1b[?7l\x1b(0\x0e\x1b[1;31m\x1b7abc";
        assert_ne!(tracked(busy).preamble(), b"");
        let modes = tracked(&[&busy[..], b"\x1bc"].concat());
        assert_eq!(modes, tracked(b""));
        assert_eq!(modes.preamble(), b"");
        assert_eq!(tracked(b"\x1b[?1049h\x1b[31m\x1b7\x1b[?1049l\x1bc"), tracked(b""));
        assert_eq!(tracked(b"\x1b[?2004h\x1b[5;9r\x1b[!p").preamble(), b"\x1b[?2004h\x1b[5;9r");
        assert_eq!(tracked(b"\x1b[5;9r\x1b[r").preamble(), b"");
        assert_eq!(tracked(b"\x1b[5r").preamble(), b"\x1b[5r");
    }

    #[test]
    fn a_checkpoint_waits_for_a_line_feed_in_ground_state() {
        let mut tracker = tracker80(10);
        let mut fed = 0;
        let mut expected = vec![0];
        for (bytes, checkpoint) in [
            (&b"0123456789ab\r\n"[..], true),
            (b"0123456789\x1b[3", false),
            (b"\n", false),
            (b"2m\r\n", true),
            (b"0123456789\x1b]0;a\n", false),
            (b"\x07\r\n", true),
            (b"0123456789\x1bP1$r\n", false),
            (b"\x1b\\\r\n", true),
        ] {
            tracker.feed(bytes);
            fed += bytes.len() as u64;
            if checkpoint {
                expected.push(fed);
            }
            assert_eq!(offsets(&tracker), expected, "after {bytes:?}");
        }
        assert_eq!(text(tracker.checkpoints().nth(2).unwrap().1.preamble()), "\x1b[0;32m");

        let mut tracker = tracker80(4);
        tracker.resize(1000, 24);
        tracker.feed("中".repeat(100).as_bytes());
        assert!(offsets(&tracker).len() > 20);
        assert!(offsets(&tracker).iter().all(|offset| offset % 3 == 0));

        let mut tracker = tracker80(4);
        tracker.feed("\x1b[31m".repeat(100).as_bytes());
        assert!(offsets(&tracker).len() > 20);
        assert!(offsets(&tracker).iter().all(|offset| offset % 5 == 0));

        let mut tracker = tracker80(4);
        tracker.feed(b"\x1b]0;");
        tracker.feed(&[b'x'; 1000]);
        tracker.feed(b"\x07");
        assert_eq!(offsets(&tracker), [0, 1005]);
    }

    #[test]
    fn a_stream_without_line_feeds_still_gets_checkpoints() {
        let mut tracker = tracker80(64);
        tracker.feed(b"\x1b[?1049h\x1b[?2004h");
        for row in 0..100 {
            tracker.feed(format!("\x1b[{};1H\x1b[1mrow {row}", row % 20 + 1).as_bytes());
        }
        let checkpoints: Vec<(u64, Modes)> = tracker.checkpoints().map(|(offset, modes)| (offset, modes.clone())).collect();
        assert!(checkpoints.len() > 10);
        for pair in checkpoints.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= 64);
            assert!(pair[1].0 - pair[0].0 <= 128 + 16);
        }
        let (offset, modes) = checkpoints.last().unwrap();
        assert!(*offset > 128);
        assert!(modes.alternate);
        assert!(text(modes.preamble()).contains("\x1b[?2004h"));

        let mut tracker = Tracker::new(5);
        tracker.resize(11, 5);
        tracker.feed(&[b'x'; 1000]);
        assert_eq!(offsets(&tracker)[..2], [0, 12]);
        assert!(tracker.checkpoints().all(|(_, modes)| modes.cursor.column < 11));
    }

    #[test]
    fn the_column_follows_printing_wide_characters_tabs_and_cursor_moves() {
        let mut tracker = tracker80(u64::MAX);
        for (bytes, column, pending) in [
            (&b"abc"[..], 3, false),
            ("中文".as_bytes(), 7, false),
            (b"\t", 8, false),
            (b"\x1b[5G", 4, false),
            (b"\x1b[3D", 1, false),
            (b"\x08", 0, false),
            (b"\x08", 0, false),
            (b"\x1b[10C", 10, false),
            (b"\x1b[3;20H", 19, false),
            (b"\x1b[2a", 21, false),
            (b"\x1b[30`", 29, false),
            (b"\x1b[A\x1b[B\x1b[5d", 29, false),
            (b"\r", 0, false),
            (b"\x1b[65535C", 79, false),
            (b"x", 79, true),
            (b"\n\x0b\x0c\x1bD\x1bM", 79, true),
            (b"\x1b[65535G", 79, false),
            (b"\x1b[1;65535H", 79, false),
            (b"\x1b[1;65535f", 79, false),
            (b"\x1b[65535D", 0, false),
            (b"\x1b[99999999C", 79, false),
            (b"\x1b7\r", 0, false),
            (b"\x1b8", 79, false),
            (b"\x1b[E", 0, false),
            (b"\x1b[80G\xe4\xb8\xad", 2, false),
            (b"\x1b[80G\t", 79, false),
            (b"\x1b[?7l\x1b[78Gabcdef", 79, true),
            (b"\t", 79, true),
            (b"\x1b[?7h\x1bE", 0, false),
            (b"\x1b[s\x1b[40G\x1b[u", 0, false),
            (b"\x1b[40G\x1b[F", 0, false),
            (b"\x1b[40G\xcc\x81", 39, false),
            (b"\x1b[5;10r", 0, false),
            (b"\x1b[40G\x1b[10;5r", 39, false),
            (b"\x1b[40G\x1b[?6h", 0, false),
            (b"\x1b[40G\x1b[?6l", 39, false),
            (b"\x1b[r", 0, false),
            (b"\x1b[40G\x07\x1b[!p", 39, false),
            (b"\x1b[12G\x1b[Z", 8, false),
            (b"\x1b[3Z", 0, false),
            (b"\x1b[2I", 16, false),
            (b"\x1b[80Gx\x1b[Z", 72, true),
            (b"y", 1, false),
            (b"\x1b[80Gx\t", 0, false),
            (b"\x1b[40G\x1b[?3h", 0, false),
        ] {
            tracker.feed(bytes);
            assert_eq!(
                (tracker.modes().cursor.column, tracker.modes().cursor.pending),
                (column, pending),
                "after {bytes:?}"
            );
        }
        tracker.feed(b"\x1b[70G");
        tracker.resize(10, 5);
        assert_eq!(tracker.modes().cursor.column, 9);

        tracker.resize(u16::MAX, 1);
        for (bytes, column) in [
            (&b"\x1b[65535G"[..], 65534),
            ("中".as_bytes(), 2),
            (b"\x1b[65535G\x1b[65535C", 65534),
            (b"\t", 65534),
            (b"x", 65534),
            (b"\t\x1b[65535C\x08", 65533),
            (b"\x1b[65535I", 65534),
            (b"\x1b[65535Z", 0),
            (b"\x1b[65534G", 65533),
        ] {
            tracker.feed(bytes);
            assert_eq!(tracker.modes().cursor.column, column, "after {bytes:?}");
        }
        assert_eq!(text(tracker.modes().preamble()), "\r\x1b[65533C");
    }

    #[test]
    fn pruned_checkpoints_stay_bounded() {
        let mut tracker = tracker80(64);
        let mut fed = 0u64;
        for line in 0..20_000 {
            let bytes = if line % 3 == 0 {
                format!("line {line}\r\n")
            } else {
                format!("\x1b[{}H{line}", line % 24)
            };
            tracker.feed(bytes.as_bytes());
            fed += bytes.len() as u64;
            tracker.prune(fed.saturating_sub(4096));
            assert!(tracker.checkpoints().count() <= 4096 / 64 + 1);
        }
        let start = fed - 4096;
        assert!(tracker.checkpoints().all(|(offset, _)| offset >= start));
        tracker.prune(u64::MAX);
        assert_eq!(tracker.checkpoints().count(), 1);
    }

    #[test]
    fn a_stream_with_no_checkpoint_in_range_replays_from_the_current_modes() {
        let mut tracker = tracker80(8);
        tracker.feed(b"aaaa\r\naaaa\r\n\x1b[?2004hb\r\ncccc\r\ndddd\r\n");
        assert_eq!(offsets(&tracker), [0, 12, 23, 35]);
        let replay = |tracker: &Tracker, start| tracker.replay(start).map(|(offset, modes)| (offset, modes.preamble()));
        assert_eq!(replay(&tracker, 0), Some((0, vec![])));
        assert_eq!(replay(&tracker, 13), Some((23, b"\x1b[?2004h".to_vec())));
        assert_eq!(replay(&tracker, 35), Some((35, b"\x1b[?2004h".to_vec())));
        assert_eq!(replay(&tracker, 36), None);
        tracker.feed(b"\x1b]0;");
        tracker.feed(&[b'x'; 1000]);
        let end = 35 + 4 + 1000;
        tracker.prune(end - 500);
        assert_eq!(offsets(&tracker), [35]);
        assert_eq!(replay(&tracker, end - 500), None);
        assert_eq!(tracker.modes().preamble(), b"\x1b[?2004h");
    }

    #[test]
    fn a_checkpoint_keeps_the_size_at_its_offset() {
        let mut tracker = Tracker::new(4);
        tracker.resize(80, 24);
        assert_eq!(tracker.replay(0).map(|(offset, modes)| (offset, modes.size())), Some((0, (80, 24))));
        tracker.feed(b"aaaa\r\n");
        tracker.resize(100, 30);
        tracker.feed(b"bbbb\r\n");
        tracker.resize(120, 40);
        tracker.resize(132, 43);
        let sizes: Vec<(u64, (u16, u16))> = tracker.checkpoints().map(|(offset, modes)| (offset, modes.size())).collect();
        assert_eq!(sizes, [(0, (80, 24)), (6, (100, 30)), (12, (132, 43))]);
        assert_eq!(tracker.modes().size(), (132, 43));
    }

    #[test]
    fn alternate_screen_bytes_stay_out_of_the_history() {
        let mut screen = sized();
        let main = split(&mut screen, b"a\r\n\x1b[?1049hfull screen\x1b[2J\x1b[Hmore\x1b[?1049lb");
        assert_eq!(text(main), "a\r\n\x1b[?1049h\r\x1b[4C\x1b[?1049lb");
        assert_eq!(screen.entry(), None);
        let unknown = b"a\x1b[?47hb\x1b[?1047hc\x1b[?47ld\x1b[?1048he\x1b[?1047l";
        assert_eq!(split(&mut sized(), unknown), unknown);
        let mut screen = sized();
        assert_eq!(
            text(split(&mut screen, b"a\x1b[?1049hx\x1b[?47ly\x1b[?1049lc")),
            "a\x1b[?1049h\r\x1b[3C\x1b[?1049lc"
        );
        assert_eq!(
            text(split(&mut screen, b"\x1b[?1049h\x1b[?1049hz\x1b[?1049l\x1b[?1049ld")),
            "\x1b[?1049h\r\x1b[3C\x1b[?1049l\x1b[?1049ld"
        );
        assert_eq!(
            text(split(&mut screen, b"\x1b[?2004;1049hq\x1b[?1;1049lr")),
            "\x1b[?2004;1049h\r\x1b[4C\x1b[?1;1049lr"
        );
    }

    #[test]
    fn modes_left_set_by_the_alternate_screen_reach_the_history() {
        let mut screen = sized();
        let mut tracker = tracker80(u64::MAX);
        let stream = b"\x1b[33m$ vim\r\n\x1b[?1049h\x1b[?2004h\x1b[?1h\x1b[5;10r\x1b[31mx\x1b(0\x1b[?1049l$ ";
        let main = split(&mut screen, stream);
        assert_eq!(
            text(main.clone()),
            "\x1b[33m$ vim\r\n\x1b[?1049h\x1b[?1h\x1b[?2004h\x1b[5;10r\x1b(0\x1b[0;31m\r\x1b[1C\x1b[?1049l$ "
        );
        tracker.feed(&main);
        assert_eq!(tracker.modes().transition(screen.modes()), b"");
        assert_eq!(text(tracker.modes().preamble()), "\x1b[?1h\x1b[?2004h\x1b[5;10r\x1b[0;33m\x1b7\r\x1b[2C");

        let mut screen = sized();
        let main = split(&mut screen, b"\x1b[?1049h\x1b[32m\x1b7\x1b[?1049l");
        assert_eq!(text(main.clone()), "\x1b[?1049h\x1b[0;32m\x1b7\x1b[?1049l");
        assert_eq!(tracked(&main).preamble(), screen.modes().preamble());
        assert_eq!(text(screen.modes().preamble()), "\x1b[0;32m\x1b[?1049h\x1b7\x1b[?1049l\x1b[0m\x1b7");
    }

    #[test]
    fn a_reset_on_the_alternate_screen_leaves_it() {
        let mut screen = Screen::new(u64::MAX);
        let main = split(&mut screen, b"x\x1b[?2004h\x1b[?1049h\x1b[?1h\x1b[32my\x1bcz\r\n");
        assert_eq!(text(main.clone()), "x\x1b[?2004h\x1b[?1049h\x1b[?1h\x1b[0;32m\x1bcz\r\n");
        assert_eq!(screen.entry(), None);
        assert!(!screen.modes().alternate);
        assert_eq!(tracked(&main).preamble(), b"");
        assert_eq!(screen.modes().preamble(), b"");
    }

    #[test]
    fn an_entry_split_across_feeds_is_found() {
        let stream = b"ab\x1b[?1049hzz\x1b[?10";
        for cut in 0..stream.len() {
            let mut screen = Screen::new(u64::MAX);
            let mut main = split(&mut screen, &stream[..cut]);
            main.extend(split(&mut screen, &stream[cut..]));
            assert_eq!(text(main), "ab\x1b[?1049h", "cut at {cut}");
            assert_eq!(screen.entry().map(|(offset, _)| *offset), Some(10), "cut at {cut}");
        }
        let mut screen = Screen::new(u64::MAX);
        let mut main = Vec::new();
        for byte in b"ab\x1b[?1049hzz\x1b[?1049lc" {
            main.extend(split(&mut screen, &[*byte]));
        }
        assert_eq!(text(main), "ab\x1b[?1049h\x1b[?1049lc");
    }

    #[test]
    fn the_entry_carries_the_modes_at_that_point() {
        let mut screen = Screen::new(u64::MAX);
        let stream = b"one\r\n\x1b[?2004h\x1b[31m\x1b[?1049h\x1b[?1000h\x1b[32m";
        split(&mut screen, stream);
        let (offset, modes) = screen.entry().unwrap().clone();
        assert_eq!(offset, stream.len() as u64 - b"\x1b[?1000h\x1b[32m".len() as u64);
        assert_eq!(text(modes.preamble()), "\x1b[?2004h\x1b[0;31m\x1b[?1049h");
        assert_eq!(text(modes.transition(screen.modes())), "\x1b[?1000h\x1b[0;32m");
        split(&mut screen, b"\x1b[?1049h\x1b[?47h");
        assert_eq!(screen.entry().map(|(at, _)| *at), Some(offset));
    }
}
