//! Mouse button, motion and wheel reporting.
//!
//! Adapted from the Alacritty application, `alacritty` 0.17.0, git commit
//! `94e7c8874e526b1e67b349d9ba30ddf81669119e` (Apache-2.0): `Processor::mouse_moved`,
//! `mouse_report`, `normal_mouse_report`, `sgr_mouse_report`, `on_mouse_press`, `on_mouse_release`,
//! `mouse_input` and `scroll_terminal` from `alacritty/src/input/mod.rs`.
//!
//! Unlike upstream, suppress reports in scrollback and preserve press ownership across Shift
//! changes during a drag. Check legacy limits before clamping to avoid false edge reports. The
//! view supplies whole vertical lines. Bound repeated reports and arrows to a screen against
//! oversized FFI input.

use super::{Mods, MouseAction, MouseButton, MouseEvent};
use crate::event::EventListener;
use crate::grid::{Dimensions, Scroll};
use crate::term::{Term, TermMode};

const MOUSE_WHEEL_UP: u8 = 64;
const MOUSE_WHEEL_DOWN: u8 = 65;

#[derive(Default)]
pub(crate) struct Mouse {
    held: [Option<bool>; 3],
    cell: Option<(u16, u16)>,
}

impl Mouse {
    pub(super) fn input<T>(&mut self, term: &Term<T>, event: &MouseEvent) -> Option<Vec<u8>> {
        let cell = clamp(term, event.col, event.row);
        let cell_changed = self.cell != Some(cell);
        self.cell = Some(cell);

        let code = match event.button {
            MouseButton::Left => Some(0),
            MouseButton::Middle => Some(1),
            MouseButton::Right => Some(2),
            MouseButton::None => None,
        };
        let mode = *term.mode();
        let free = !event.mods.contains(Mods::SHIFT) && reporting(term);
        let (code, pressed) = match event.action {
            MouseAction::Press => {
                let code = code?;
                self.held[usize::from(code)] = Some(free);
                if !free {
                    return None;
                }
                (code, true)
            }
            MouseAction::Release => {
                let code = code?;
                if !(self.held[usize::from(code)].take().unwrap_or(free) && reporting(term)) {
                    return None;
                }
                (code, false)
            }
            MouseAction::Move if cell_changed && mode.intersects(TermMode::MOUSE_MOTION | TermMode::MOUSE_DRAG) => {
                match self.held.iter().enumerate().find_map(|(button, held)| held.map(|reported| (button, reported))) {
                    Some((button, true)) if reporting(term) => (32 + button as u8, true),
                    Some(_) => return None,
                    None if free && mode.contains(TermMode::MOUSE_MOTION) => (35, true),
                    None => return None,
                }
            }
            MouseAction::Move => return None,
        };

        report(mode, (event.col, event.row), cell, code, pressed, event.mods)
    }

    pub(super) fn wheel<T: EventListener>(&mut self, term: &mut Term<T>, lines: i32, col: u16, row: u16, mods: Mods) -> Vec<u8> {
        let cell = clamp(term, col, row);
        self.cell = Some(cell);
        let mode = *term.mode();
        let count = (lines.unsigned_abs() as usize).min(term.screen_lines());

        if reporting(term) {
            let code = if lines > 0 { MOUSE_WHEEL_UP } else { MOUSE_WHEEL_DOWN };
            (0..count).filter_map(|_| report(mode, (col, row), cell, code, true, mods)).flatten().collect()
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !mods.contains(Mods::SHIFT) {
            let line_cmd: &[u8] = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
            line_cmd.repeat(count)
        } else {
            term.scroll_display(Scroll::Delta(lines));
            Vec::new()
        }
    }
}

fn clamp<T>(term: &Term<T>, col: u16, row: u16) -> (u16, u16) {
    (col.min(term.columns() as u16 - 1), row.min(term.screen_lines() as u16 - 1))
}

fn reporting<T>(term: &Term<T>) -> bool {
    term.mode().intersects(TermMode::MOUSE_MODE) && term.grid().display_offset() == 0
}

fn report(mode: TermMode, position: (u16, u16), cell: (u16, u16), button: u8, pressed: bool, modifiers: Mods) -> Option<Vec<u8>> {
    let mut mods = 0;
    if modifiers.contains(Mods::SHIFT) {
        mods += 4;
    }
    if modifiers.contains(Mods::ALT) {
        mods += 8;
    }
    if modifiers.contains(Mods::CTRL) {
        mods += 16;
    }

    if mode.contains(TermMode::SGR_MOUSE) {
        Some(sgr_mouse_report(cell, button + mods, pressed))
    } else if !pressed {
        normal_mouse_report(mode, position, cell, 3 + mods)
    } else {
        normal_mouse_report(mode, position, cell, button + mods)
    }
}

fn normal_mouse_report(mode: TermMode, position: (u16, u16), (column, line): (u16, u16), button: u8) -> Option<Vec<u8>> {
    let (column, line) = (usize::from(column), usize::from(line));
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);

    let max_point = if utf8 { 2015 } else { 223 };

    if position.0 >= max_point || position.1 >= max_point {
        return None;
    }

    let mut msg = vec![b'\x1b', b'[', b'M', 32 + button];

    let mouse_pos_encode = |pos: usize| -> Vec<u8> {
        let pos = 32 + 1 + pos;
        let first = 0xC0 + pos / 64;
        let second = 0x80 + (pos & 63);
        vec![first as u8, second as u8]
    };

    if utf8 && column >= 95 {
        msg.append(&mut mouse_pos_encode(column));
    } else {
        msg.push(32 + 1 + column as u8);
    }

    if utf8 && line >= 95 {
        msg.append(&mut mouse_pos_encode(line));
    } else {
        msg.push(32 + 1 + line as u8);
    }

    Some(msg)
}

fn sgr_mouse_report((column, line): (u16, u16), button: u8, pressed: bool) -> Vec<u8> {
    let c = if pressed { 'M' } else { 'm' };
    format!("\x1b[<{};{};{}{}", button, column + 1, line + 1, c).into_bytes()
}
