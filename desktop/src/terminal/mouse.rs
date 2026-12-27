//! Mirrors RokanTerminal/TerminalView+Input.swift. Capture drags across pane boundaries.
//! Link clicks must still refer to the same drawn frame, grid, origin and cell at release.
//! On Linux a selection goes to the primary selection when the button is released, and the middle button pastes from it.
//! Wayland takes the selection only with the serial of a recent press, which is then the press that began it.

#[cfg(target_os = "linux")]
use super::view::Input;
use super::{keys::mods, view::TerminalView};
use gpui_kit::{Context, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollDelta, ScrollEvent, Window, point, px};
use rokan_term::{
    input::{MouseAction, MouseButton as Button, MouseEvent},
    interact::{SelectionKind, Side},
};

#[derive(PartialEq)]
struct LinkPress {
    generation: u64,
    grid: (u16, u16),
    origin: Point<Pixels>,
    col: u16,
    row: u16,
}

#[derive(Default)]
pub(super) struct Pointer {
    button: Option<MouseButton>,
    selects: bool,
    link: Option<LinkPress>,
    lines: f32,
}

fn report(button: Option<MouseButton>, action: MouseAction, modifiers: Modifiers, (col, row, _): (u16, u16, Side)) -> MouseEvent {
    let button = match button {
        Some(MouseButton::Left) => Button::Left,
        Some(MouseButton::Middle) => Button::Middle,
        Some(MouseButton::Right) => Button::Right,
        _ => Button::None,
    };
    MouseEvent {
        button,
        action,
        col,
        row,
        mods: mods(modifiers),
    }
}

impl TerminalView {
    fn position(&self, at: Point<Pixels>) -> (f32, f32) {
        let offset = at - self.bounds().unwrap_or_default().origin;
        (
            (f32::from(offset.x) - self.pad()) / self.cell().width,
            (f32::from(offset.y) - self.pad()) / self.cell().height,
        )
    }

    fn cell_at(&self, at: Point<Pixels>) -> (u16, u16, Side) {
        let (x, y) = self.position(at);
        let (cols, rows) = self.grid();
        let side = if x.fract() < 0.5 { Side::Left } else { Side::Right };
        ((x as u16).min(cols.saturating_sub(1)), (y as u16).min(rows.saturating_sub(1)), side)
    }

    fn link_press(&self, at: Point<Pixels>) -> Option<LinkPress> {
        let (x, y) = self.position(at);
        let grid = self.grid();
        if x < 0. || y < 0. || x >= f32::from(grid.0) || y >= f32::from(grid.1) {
            return None;
        }
        Some(LinkPress {
            generation: self.drawn_generation(),
            grid,
            origin: self.bounds()?.origin + point(px(self.pad()), px(self.pad())),
            col: x as u16,
            row: y as u16,
        })
    }

    pub(super) fn mouse_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(e.button, MouseButton::Navigate(_)) || self.available().is_none() {
            return;
        }
        self.activate(w, cx);
        self.pointer.link = None;
        self.pointer.button = None;
        if e.button == MouseButton::Left && e.modifiers.control {
            self.pointer.link = self.link_press(e.position);
            return;
        }
        self.pointer.button = Some(e.button);
        let cell = self.cell_at(e.position);
        let Some(t) = &self.terminal else { return };
        let reported = t.mouse(&report(Some(e.button), MouseAction::Press, e.modifiers, cell));
        self.pointer.selects = !reported && e.button == MouseButton::Left;
        if self.pointer.selects {
            let kind = match e.click_count {
                2 => SelectionKind::Semantic,
                3.. => SelectionKind::Lines,
                _ if e.modifiers.alt => SelectionKind::Block,
                _ => SelectionKind::Simple,
            };
            t.select_start(kind, cell.0, cell.1, cell.2);
        } else if !reported && e.button == MouseButton::Right {
            self.show_menu(e.position, cx);
        } else {
            #[cfg(target_os = "linux")]
            if !reported
                && e.button == MouseButton::Middle
                && let Some(text) = cx.read_from_primary().and_then(|item| item.text())
            {
                self.share(Input::Paste(&text));
            }
        }
    }

    pub(super) fn mouse_move(&mut self, e: &MouseMoveEvent) {
        if e.pressed_button.is_some() {
            self.pointer.link = None;
            if self.pointer.button != e.pressed_button {
                return;
            }
        }
        let Some(t) = self.available() else { return };
        let cell = self.cell_at(e.position);
        t.mouse(&report(e.pressed_button, MouseAction::Move, e.modifiers, cell));
        if self.pointer.selects && e.pressed_button == Some(MouseButton::Left) {
            t.select_update(cell.0, cell.1, cell.2);
        }
    }

    pub(super) fn mouse_up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Left
            && let Some(press) = self.pointer.link.take()
        {
            if self.link_press(e.position).as_ref() == Some(&press)
                && let Some(uri) = self.available().and_then(|t| t.link_at(press.generation, press.col, press.row))
            {
                self.open_link(uri, w, cx);
            }
        } else if self.pointer.button == Some(e.button) {
            self.pointer.button = None;
            if let Some(t) = self.available() {
                t.mouse(&report(Some(e.button), MouseAction::Release, e.modifiers, self.cell_at(e.position)));
                #[cfg(target_os = "linux")]
                if self.pointer.selects
                    && let Some(text) = t.selection_text().filter(|text| !text.is_empty())
                {
                    cx.write_to_primary(gpui_kit::ClipboardItem::new_string(text));
                }
            }
        }
    }

    pub(super) fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.pointer.lines += match e.delta {
            ScrollDelta::Pixels(p) => f32::from(p.y) / self.cell().height,
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pages(p) => p.y * f32::from(self.grid().1),
        };
        let lines = self.pointer.lines as i32;
        self.pointer.lines -= lines as f32;
        if lines != 0
            && let Some(t) = self.available()
        {
            let (col, row, _) = self.cell_at(e.position);
            t.wheel(lines, col, row, mods(e.modifiers));
        }
        cx.stop_propagation();
    }
}
