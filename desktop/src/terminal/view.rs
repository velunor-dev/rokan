//! Terminal view backed by core frames. Row generations are comparable only within a binding
//! and layout. A reconnect needs a fresh wake channel. Clear the core waker before dropping the
//! task so a late wake cannot reach a replacement session. Closed sessions retain the last
//! drawing. Input mirrors RokanTerminal/TerminalView+Input.swift. Replay before encoding so
//! each receiver uses its own cursor and bracketed paste modes. A button can take Return and move the
//! focus here while it is held, so repeats of Return count only after a press that this view sent.
//!
//! During composition leave keys to the input method and send only committed text. The document
//! contains just marked text in UTF-16 offsets. Keep selection inside the insertion since GPUI
//! walks back from its end for candidate placement. SELECTION is outside the frame RGB range.
//!
//! Shaping is the slow part of a frame when every row is new, so most characters are shaped once per font and their
//! glyphs placed on the grid from then on; `grid::pieces` says which text still has to be shaped together. A glyph's
//! place is where its baseline starts, from the top left corner of its run. When the font changes, the rows are laid out
//! again from their models too, because a closed session has no frame to take them from.
//!
//! The grid stays while a dock slides (`Store::sliding`) and takes the final size after it, so the remote end is told
//! once and not at every frame.
//!
//! shortcut: oversized glyphs are clipped, scale down if the glyph comparison needs it
//! shortcut: text shaped together relies on shape_line's forced advance, so a substitution that changes the
//! glyph count (some ligatures) can shift the rest of the piece; position glyphs by source index if
//! the glyph screenshot shows it
//! shortcut: underline and strike thickness is fixed, scale if larger fonts need it
//! shortcut: whether the terminal font is installed is checked once per settings snapshot, because
//! listing the system fonts takes tens of milliseconds and every shown terminal asked; a font
//! installed or removed while the setting stays the same is seen after a settings change or a
//! restart, listen for font collection changes if users need it sooner

use super::{grid, mouse::Pointer, search::SearchBar};
use crate::bridge::Store;
use crate::shortcuts::{Find, NextPrompt, PreviousPrompt};
use crate::terminal::element::TerminalElement;
use crate::terminal::grid::{CursorModel, RowModel, Run, cursor, grid_for, layout_row, pieces};
use crate::terminal::keys::key_event;
use crate::theme::{Theme, ThemeColorName};
use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, BorderStyle, Bounds, ContentMask, Context, Entity, EntityInputHandler, FocusHandle, Focusable, FontId, GlyphId, Hsla, KeyDownEvent, KeyUpEvent,
    Pixels, ShapedLine, SharedString, StrikethroughStyle, Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, font, point, px, quad,
    rgb, size, transparent_black, underline_y_offset,
};
use rokan_app::sessions::{SessionTarget, SessionView, Sessions};
use rokan_term::input::{Key, KeyEvent, NamedKey};
use rokan_term::session::{TermSize, Terminal};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const SELECTION: u32 = 0xFF00_0000;
const BLINK: Duration = Duration::from_millis(600);
const FALLBACK: &str = "JetBrains Mono";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub descent: f32,
}

#[cfg(test)]
thread_local! {
    static FONT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn terminal_family(window: &Window, theme: &Theme) -> SharedString {
    let family = &theme.terminal_family;
    let known = *theme.terminal_installed.get_or_init(|| {
        #[cfg(test)]
        FONT_CHECKS.set(FONT_CHECKS.get() + 1);
        window.text_system().all_font_names().iter().any(|name| name == family.as_ref())
    });
    if known { family.clone() } else { FALLBACK.into() }
}

pub fn measure_cell(window: &Window, family: &str, size: f32) -> CellMetrics {
    let (text, scale, size) = (window.text_system(), window.scale_factor(), px(size));
    let id = text.resolve_font(&font(family.to_owned()));
    let advance = text.advance(id, size, 'M').map_or(size * 0.6, |advance| advance.width);
    let (ascent, descent) = (f32::from(text.ascent(id, size)), f32::from(text.descent(id, size)).abs());
    CellMetrics {
        width: (f32::from(advance) * scale).ceil() / scale,
        height: ((ascent + descent) * scale).ceil() / scale,
        ascent,
        descent,
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    at: gpui_kit::Point<Pixels>,
    font: FontId,
    id: GlyphId,
    emoji: bool,
}

struct Row {
    model: RowModel,
    glyphs: Vec<Vec<Glyph>>,
}

#[derive(PartialEq)]
struct Seen {
    generation: Option<u64>,
    family: SharedString,
    size: f32,
    pad: f32,
    link: Hsla,
}

pub struct TerminalView {
    pub(super) store: Entity<Store>,
    sessions: Arc<Sessions>,
    session: String,
    title: SharedString,
    pub(super) drops: Entity<super::drops::Drops>,
    pub(super) local: bool,
    pub(super) page_search: bool,
    dimmed: bool,
    reported: bool,
    return_down: bool,
    pub(super) pointer: Pointer,
    pub(super) search: Option<Entity<SearchBar>>,
    pub(super) menu: Option<(gpui_kit::Point<Pixels>, Entity<bool>)>,
    seen: Seen,
    pub(super) terminal: Option<Arc<Terminal>>,
    wake: Option<Task<()>>,
    focus: FocusHandle,
    face: (SharedString, f32, f32),
    family: SharedString,
    cell: CellMetrics,
    pinned: bool,
    pad: f32,
    stale: bool,
    frame_pending: bool,
    rows: Rc<RefCell<Vec<Row>>>,
    glyphs: HashMap<(char, bool, bool), Vec<Glyph>>,
    bounds: Option<Bounds<Pixels>>,
    grid: (u16, u16),
    background: u32,
    cursor: Option<CursorModel>,
    live: bool,
    lit: bool,
    blink: Option<Task<()>>,
    drawn_generation: u64,
    shaped: u64,
    draws: u64,
    generation_draws: u64,
    marked: Rc<String>,
    selected: Range<usize>,
    candidate: Option<Bounds<Pixels>>,
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn utf8_offset(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    let reached = |(_, ch): &(usize, char)| {
        let at = units >= utf16;
        units += ch.len_utf16();
        at
    };
    text.char_indices().find(reached).map_or(text.len(), |(index, _)| index)
}

fn color(rgb_value: u32) -> Hsla {
    rgb(rgb_value).into()
}

fn seen(store: &Store, session: &str) -> Seen {
    let generation = store.sessions().sessions.iter().find(|view| view.id == session).map(|view| view.generation);
    let theme = store.theme();
    Seen {
        generation,
        family: theme.terminal_family.clone(),
        size: theme.terminal_size,
        pad: theme.metrics.spacing[1],
        link: theme.color(ThemeColorName::ChartBlue),
    }
}

pub(super) enum Input<'a> {
    Key(&'a KeyEvent),
    Text(&'a str),
    Paste(&'a str),
}

impl TerminalView {
    pub(super) fn new(
        store: Entity<Store>,
        session: &SessionView,
        drops: Entity<super::drops::Drops>,
        window: &mut Window,
        cx: &mut Context<TerminalView>,
    ) -> TerminalView {
        cx.observe(&drops, |_, _, cx| cx.notify()).detach();
        cx.observe(&store, |this, store, cx| {
            let store = store.read(cx);
            let seen = seen(store, &this.session);
            if this.search.is_some() && store.sessions().focused.as_deref() != Some(&this.session) {
                this.dismiss_search();
                cx.notify();
            }
            if seen != this.seen {
                let rebind = seen.generation.is_some() && seen.generation != this.seen.generation;
                this.seen = seen;
                this.frame_pending = true;
                if rebind {
                    this.bind(cx);
                }
                cx.notify();
            }
        })
        .detach();
        cx.on_release(|this, _| this.unbind()).detach();
        cx.observe_window_activation(window, Self::report_focus).detach();
        cx.observe(&store.read(cx).sliding.clone(), |this, _, cx| {
            this.frame_pending = true;
            cx.notify()
        })
        .detach();
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, Self::report_focus).detach();
        cx.on_blur(&focus, window, |this, w, cx| {
            this.unmark();
            (this.blink, this.lit) = (None, true);
            this.report_focus(w, cx);
        })
        .detach();
        let seen = seen(store.read(cx), &session.id);
        let mut view = TerminalView {
            sessions: store.read(cx).core().sessions(),
            drops,
            local: matches!(session.target, SessionTarget::Local),
            page_search: false,
            dimmed: false,
            reported: false,
            return_down: false,
            pointer: Pointer::default(),
            search: None,
            menu: None,
            store,
            session: session.id.clone(),
            title: session.title.clone().into(),
            pad: seen.pad,
            seen,
            terminal: None,
            wake: None,
            focus,
            face: (SharedString::default(), 0.0, 0.0),
            family: SharedString::default(),
            cell: CellMetrics {
                width: 1.0,
                height: 1.0,
                ascent: 1.0,
                descent: 0.0,
            },
            pinned: false,
            stale: false,
            frame_pending: true,
            rows: Rc::default(),
            glyphs: HashMap::new(),
            bounds: None,
            grid: (0, 0),
            background: 0,
            cursor: None,
            live: false,
            lit: true,
            blink: None,
            drawn_generation: 0,
            shaped: 0,
            draws: 0,
            generation_draws: 0,
            marked: Rc::default(),
            selected: 0..0,
            candidate: None,
        };
        view.bind(cx);
        view
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn grid(&self) -> (u16, u16) {
        self.grid
    }

    pub fn cell(&self) -> CellMetrics {
        self.cell
    }

    pub fn pad(&self) -> f32 {
        self.pad
    }

    pub fn drawn_generation(&self) -> u64 {
        self.drawn_generation
    }

    pub fn shaped(&self) -> u64 {
        self.shaped
    }

    pub fn draws(&self) -> u64 {
        self.draws
    }

    pub fn generation_draws(&self) -> u64 {
        self.generation_draws
    }

    pub(crate) fn has_line(&self, line: &str) -> bool {
        self.rows.borrow().iter().any(|row| row.model.text == line)
    }

    pub fn text(&self) -> String {
        self.rows.borrow().iter().map(|row| row.model.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    pub fn char_at(&self, col: u16, row: u16) -> Option<char> {
        let rows = self.rows.borrow();
        let runs = &rows.get(usize::from(row)).filter(|_| col < self.grid.0)?.model.runs;
        let Some(run) = runs.iter().find(|run| (run.col..run.col + run.cells).contains(&col)) else {
            return Some(' ');
        };
        run.text.chars().nth(if run.fixed { usize::from(col - run.col) } else { 0 })
    }

    pub fn cursor_cell(&self) -> (u16, u16) {
        self.cursor.as_ref().map_or((0, 0), |cursor| (cursor.col, cursor.row))
    }

    pub fn marked(&self) -> &str {
        &self.marked
    }

    #[cfg(test)]
    pub fn blinking(&self) -> bool {
        self.blink.is_some()
    }

    #[cfg(test)]
    pub fn pin_cell(&mut self, cell: CellMetrics) {
        self.cell = cell;
        self.pinned = true;
    }

    pub(super) fn unbind(&mut self) {
        self.dismiss_search();
        self.pointer = Pointer::default();
        self.menu = None;
        if let Some(terminal) = self.terminal.take() {
            if self.reported {
                terminal.focus(false);
            }
            terminal.set_frame_waker(None);
        }
        self.wake = None;
        self.unmark();
    }

    fn unmark(&mut self) {
        Rc::make_mut(&mut self.marked).clear();
        self.selected = 0..0;
    }

    fn bind(&mut self, cx: &mut Context<TerminalView>) {
        self.unbind();
        self.terminal = self.sessions.terminal(&self.session);
        self.drawn_generation = 0;
        self.stale = true;
        let Some(terminal) = &self.terminal else { return };
        if self.reported {
            terminal.focus(true);
        }
        let (signal, mut signals) = mpsc::unbounded();
        let queued = Arc::new(AtomicBool::new(false));
        let handled = queued.clone();
        terminal.set_frame_waker(Some(Box::new(move || {
            if !queued.swap(true, Ordering::SeqCst) {
                let _ = signal.unbounded_send(());
            }
        })));
        self.wake = Some(cx.spawn(async move |this, cx| {
            while signals.next().await.is_some() {
                handled.store(false, Ordering::SeqCst);
                if this
                    .update(cx, |view, cx| {
                        view.frame_pending = true;
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    pub(super) fn available(&self) -> Option<&Arc<Terminal>> {
        self.terminal.as_ref().filter(|t| !t.is_closed() && self.sessions.input_unlocked())
    }

    pub(super) fn activate(&self, window: &mut Window, cx: &mut App) {
        self.sessions.focus(self.session.clone());
        self.focus.focus(window, cx);
    }

    fn report_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.focused(window);
        self.return_down &= focused;
        if self.reported != focused {
            self.reported = focused;
            if let Some(t) = self.available() {
                t.focus(focused)
            }
        }
        cx.notify();
    }

    pub fn set_dimmed(&mut self, dimmed: bool, cx: &mut Context<Self>) {
        if self.dimmed != dimmed {
            self.dimmed = dimmed;
            cx.notify();
        }
    }

    pub fn fill(&self, text: &str) {
        if let Some(t) = self.available() {
            t.paste(text);
        }
    }

    pub(super) fn share(&self, input: Input) {
        let Some(terminal) = self.available() else { return };
        let send = |terminal: &Terminal| match input {
            Input::Key(key) => terminal.key(key),
            Input::Text(text) => terminal.text(text),
            Input::Paste(text) => terminal.paste(text),
        };
        send(terminal);
        for peer in self.sessions.sync_terminals(self.session.clone()) {
            send(&peer);
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<TerminalView>) {
        if !self.marked.is_empty() {
            return;
        }
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.platform {
            return;
        }
        let Some(terminal) = self.available() else { return };
        match (m.control, m.shift, m.alt, key.key.as_str()) {
            (true, true, false, "c") | (true, false, false, "insert") => {
                self.copy(cx);
            }
            (true, false, false, "c") if self.copy(cx) => terminal.select_clear(),
            (true, true, false, "v") | (false, true, false, "insert") => Self::paste(self, cx),
            (false, true, false, "pageup") => terminal.scroll_display(i32::from(self.grid.1)),
            (false, true, false, "pagedown") => terminal.scroll_display(-i32::from(self.grid.1)),
            (false, true, false, "end") => terminal.scroll_to_bottom(),
            _ => {
                let Some(event) = key_event(key, event.is_held, self.store.read(cx).settings().option_as_meta) else {
                    return;
                };
                let enter = event.key == Key::Named(NamedKey::Enter);
                self.return_down |= enter && !event.repeat;
                if !enter || self.return_down {
                    self.share(Input::Key(&event));
                }
            }
        }
        cx.stop_propagation();
    }

    fn focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.is_window_active()
    }

    fn shape(&self, text: &str, run: &Run, window: &Window) -> Vec<Glyph> {
        let face = font(self.family.clone());
        let face = if run.bold { face.bold() } else { face };
        let style = TextRun {
            len: text.len(),
            font: if run.italic { face.italic() } else { face },
            ..Default::default()
        };
        let width = run.fixed.then_some(px(self.cell.width));
        let line = window.text_system().layout_line(text, px(self.face.1), &[style], width);
        let spare = px(self.cell.width * f32::from(run.cells)) - line.width;
        let left = if run.fixed { px(0.0) } else { spare.max(px(0.0)) / 2.0 };
        let base = (px(self.cell.height) - line.ascent - line.descent) / 2.0 + line.ascent;
        let glyphs = line.runs.iter().flat_map(|part| part.glyphs.iter().map(move |glyph| (part.font_id, glyph)));
        glyphs
            .map(|(font, glyph)| Glyph {
                at: point(left, base) + glyph.position,
                font,
                id: glyph.id,
                emoji: glyph.is_emoji,
            })
            .collect()
    }

    fn glyphs(&mut self, run: &Run, window: &Window) -> Vec<Glyph> {
        let mut placed = Vec::with_capacity(run.cells.into());
        let mut place = |col: u16, glyphs: &[Glyph]| {
            let left = point(px(self.cell.width * f32::from(col)), px(0.0));
            placed.extend(glyphs.iter().map(|glyph| Glyph { at: glyph.at + left, ..*glyph }));
        };
        for (col, piece) in pieces(&run.text) {
            let mut chars = piece.chars();
            let alone = chars.next().filter(|_| chars.next().is_none()).map(|ch| (ch, run.bold, run.italic));
            if let Some(glyphs) = alone.and_then(|key| self.glyphs.get(&key)) {
                place(col, glyphs);
                continue;
            }
            let glyphs = self.shape(piece, run, window);
            place(col, &glyphs);
            if let Some(key) = alone {
                self.glyphs.insert(key, glyphs);
            }
        }
        placed
    }

    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &Window, cx: &App) {
        let scale = window.scale_factor();
        let face = (self.seen.family.clone(), self.seen.size, scale);
        if face != self.face {
            self.family = terminal_family(window, self.store.read(cx).theme());
            if !self.pinned {
                self.cell = measure_cell(window, &self.family, face.1);
            }
            self.face = face;
            self.glyphs.clear();
            let rows = self.rows.clone();
            for row in rows.borrow_mut().iter_mut() {
                row.glyphs = row.model.runs.iter().map(|run| self.glyphs(run, window)).collect();
            }
            self.stale = true;
        }
        self.pad = self.seen.pad;
        let (cols, rows) = grid_for(bounds.size.width.into(), bounds.size.height.into(), self.pad, self.cell.width, self.cell.height);
        let wanted = TermSize {
            cols,
            rows,
            cell_width: (self.cell.width * scale).round() as u16,
            cell_height: (self.cell.height * scale).round() as u16,
        };
        let sliding = *self.store.read(cx).sliding.read(cx);
        if let Some(terminal) = self.terminal.as_ref().filter(|terminal| !sliding && terminal.size() != wanted) {
            terminal.resize(wanted);
        }
        let frame = self.terminal.as_ref().and_then(|terminal| terminal.acquire());
        self.live = frame.is_some();
        if !self.live {
            self.unmark();
        }
        if let Some(frame) = frame {
            let rows = self.rows.clone();
            let mut cache = rows.borrow_mut();
            let header = frame.header();
            let grid = (header.cols, header.rows);
            if self.stale || grid != self.grid || header.background != self.background {
                cache.clear();
            }
            let all = cache.is_empty();
            for (row, generation) in (0..).zip(frame.row_generations()) {
                if all || *generation > self.drawn_generation {
                    let model = layout_row(&frame, row, SELECTION);
                    let glyphs = model.runs.iter().map(|run| self.glyphs(run, window)).collect();
                    match cache.get_mut(usize::from(row)) {
                        Some(slot) => *slot = Row { model, glyphs },
                        None => cache.push(Row { model, glyphs }),
                    }
                    self.shaped += 1;
                }
            }
            if header.generation > self.drawn_generation {
                self.generation_draws += 1;
            }
            (self.stale, self.grid, self.background) = (false, grid, header.background);
            self.drawn_generation = header.generation;
            self.cursor = Some(cursor(&frame));
        }
        self.frame_pending = false;
    }

    fn sync_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        let blinking = self.live
            && !self.dimmed
            && crate::ui::motion::enabled(window, cx)
            && self.focused(window)
            && self.cursor.as_ref().is_some_and(|cursor| cursor.blinking && cursor.shape != 0);
        if !blinking {
            (self.blink, self.lit) = (None, true);
        } else if self.blink.is_none() {
            self.blink = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(BLINK).await;
                    let toggled = this.update(cx, |this, cx| {
                        this.lit = !this.lit;
                        cx.notify();
                    });
                    if toggled.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    pub(super) fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.bounds != Some(bounds) {
            self.bounds = Some(bounds);
            self.prepare(bounds, window, cx);
            cx.notify();
        }
    }

    pub(super) fn colors(&self, cx: &App) -> (Hsla, Hsla) {
        let theme = self.store.read(cx).theme();
        (theme.color(ThemeColorName::SelectionRow), theme.color(ThemeColorName::StatusWarn))
    }

    pub(crate) fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds
    }

    fn sync_candidate(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let candidate = Some(self.snapshot(window).caret(bounds, utf16_len(&self.marked), window));
        if candidate != self.candidate {
            self.candidate = candidate;
            window.invalidate_character_coordinates();
        }
    }

    pub(super) fn snapshot(&self, window: &Window) -> Snapshot {
        Snapshot {
            rows: self.rows.clone(),
            cell: self.cell,
            pad: self.pad,
            cursor: self.cursor,
            background: self.background,
            lit: self.lit,
            focused: self.focused(window),
            family: self.family.clone(),
            font_size: self.face.1,
            link: self.seen.link,
            marked: self.marked.clone(),
        }
    }
}

pub(super) struct Snapshot {
    rows: Rc<RefCell<Vec<Row>>>,
    cell: CellMetrics,
    pad: f32,
    cursor: Option<CursorModel>,
    background: u32,
    lit: bool,
    focused: bool,
    family: SharedString,
    font_size: f32,
    link: Hsla,
    marked: Rc<String>,
}

impl Snapshot {
    fn cells(&self, origin: gpui_kit::Point<Pixels>, col: u16, row: usize, cells: u16) -> Bounds<Pixels> {
        let (width, height) = (px(self.cell.width), px(self.cell.height));
        Bounds::new(
            point(origin.x + width * f32::from(col), origin.y + height * row as f32),
            size(width * f32::from(cells), height),
        )
    }

    fn paint_run(&self, run: &Run, glyphs: &[Glyph], text_color: Hsla, origin: gpui_kit::Point<Pixels>, row: usize, window: &mut Window) {
        let room = self.cells(origin, run.col, row, run.cells);
        let paint = |window: &mut Window| {
            let [height, ascent, descent] = [self.cell.height, self.cell.ascent, self.cell.descent].map(px);
            if let Some(underline) = run.underline {
                let style = UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(if underline.color == grid::LINK { self.link } else { color(underline.color) }),
                    wavy: underline.wavy,
                };
                let top = underline_y_offset(height, ascent, descent);
                window.paint_underline(room.origin + point(px(0.0), top), room.size.width, &style);
            }
            if run.strikeout {
                let style = StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(text_color),
                };
                let top = (ascent * 0.5 + (height - ascent - descent) / 2.0 + ascent) * 0.5;
                window.paint_strikethrough(room.origin + point(px(0.0), top), room.size.width, &style);
            }
            for glyph in glyphs {
                let at = room.origin + glyph.at;
                let _ = if glyph.emoji {
                    window.paint_emoji(at, glyph.font, glyph.id, px(self.font_size))
                } else {
                    window.paint_glyph(at, glyph.font, glyph.id, px(self.font_size), text_color)
                };
            }
        };
        if run.fixed {
            paint(window);
        } else {
            window.with_content_mask(Some(ContentMask { bounds: room }), paint);
        }
    }

    pub(super) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App, (selection, warn): (Hsla, Hsla)) {
        let origin = bounds.origin + point(px(self.pad), px(self.pad));

        window.paint_quad(fill(bounds, color(self.background)));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (index, row) in self.rows.borrow().iter().enumerate() {
                for span in &row.model.backgrounds {
                    let span_color = match span.color {
                        SELECTION => selection,
                        grid::MATCH => warn.opacity(0.35),
                        grid::FOCUSED => warn,
                        other => color(other),
                    };
                    window.paint_quad(fill(self.cells(origin, span.col, index, span.cells), span_color));
                }
            }
            window.paint_layer(bounds, |window| {
                for (index, row) in self.rows.borrow().iter().enumerate() {
                    for (run, glyphs) in row.model.runs.iter().zip(&row.glyphs) {
                        self.paint_run(run, glyphs, color(run.fg), origin, index, window);
                    }
                }
            });
            self.paint_cursor(origin, window);
            self.paint_composition(bounds, window, cx);
        });
    }

    fn composition(&self, text: &str, window: &Window) -> ShapedLine {
        let fg = color(self.cursor.as_ref().map_or(0, |cursor| cursor.color));
        let style = TextRun {
            len: text.len(),
            font: font(self.family.clone()),
            color: fg,
            underline: Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(fg),
                wavy: false,
            }),
            ..Default::default()
        };
        window.text_system().shape_line(text.to_owned().into(), px(self.font_size), &[style], None)
    }

    fn caret(&self, bounds: Bounds<Pixels>, utf16: usize, window: &Window) -> Bounds<Pixels> {
        let (col, row) = self.cursor.map_or((0, 0), |c| (c.col, c.row));
        let cell = self.cells(bounds.origin + point(px(self.pad), px(self.pad)), col, usize::from(row), 1);
        let before = &self.marked[..utf8_offset(&self.marked, utf16)];
        let width = if before.is_empty() {
            px(0.0)
        } else {
            self.composition(before, window).width()
        };
        Bounds::new(point(cell.origin.x + width, cell.origin.y), cell.size)
    }

    fn paint_composition(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        if self.marked.is_empty() {
            return;
        }
        let line = self.composition(&self.marked, window);
        let cell = self.caret(bounds, 0, window);
        window.paint_quad(fill(Bounds::new(cell.origin, size(line.width(), cell.size.height)), color(self.background)));
        let _ = line.paint(cell.origin, cell.size.height, TextAlign::Left, None, window, cx);
    }

    fn paint_cursor(&self, origin: gpui_kit::Point<Pixels>, window: &mut Window) {
        let Some(cursor) = self.cursor.as_ref().filter(|cursor| cursor.shape != 0 && self.lit) else {
            return;
        };
        let row = usize::from(cursor.row);
        let rows = self.rows.borrow();
        let run = rows.get(row).and_then(|row| {
            let mut runs = row.model.runs.iter().zip(&row.glyphs);
            runs.find(|(run, _)| (run.col..run.col + run.cells).contains(&cursor.col))
        });
        let cell = match run {
            Some((run, _)) if !run.fixed => self.cells(origin, run.col, row, run.cells),
            _ => self.cells(origin, cursor.col, row, 1),
        };
        let scale = window.scale_factor();
        let thick = px((self.cell.width * scale / 8.0).round().max(1.0) / scale);
        let cursor_color = color(cursor.color);
        match cursor.shape {
            1 if self.focused => {
                window.paint_quad(fill(cell, cursor_color));
                if let Some((run, glyphs)) = run {
                    window.with_content_mask(Some(ContentMask { bounds: cell }), |window| {
                        self.paint_run(run, glyphs, color(self.background), origin, row, window)
                    });
                }
            }
            2 if self.focused => window.paint_quad(fill(
                Bounds::new(point(cell.left(), cell.bottom() - thick), size(cell.size.width, thick)),
                cursor_color,
            )),
            3 if self.focused => window.paint_quad(fill(Bounds::new(cell.origin, size(thick, cell.size.height)), cursor_color)),
            _ => window.paint_quad(quad(cell, px(0.0), transparent_black(), px(1.0 / scale), cursor_color, BorderStyle::Solid)),
        }
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<TerminalView>) -> Option<String> {
        if range.start > range.end {
            return None;
        }
        let range = utf8_offset(&self.marked, range.start)..utf8_offset(&self.marked, range.end);
        *adjusted = Some(utf16_len(&self.marked[..range.start])..utf16_len(&self.marked[..range.end]));
        Some(self.marked[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<TerminalView>) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.selected.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<TerminalView>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..utf16_len(&self.marked))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<TerminalView>) {
        if !self.marked.is_empty() {
            self.unmark();
            cx.notify();
        }
    }

    fn paste(&mut self, item: gpui_kit::ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_item(item, cx);
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, w: &mut Window, cx: &mut Context<TerminalView>) {
        self.unmark_text(w, cx);
        if !text.is_empty() {
            self.share(Input::Text(text));
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<TerminalView>,
    ) {
        if range.as_ref().is_some_and(|range| range.start > range.end) {
            return;
        }
        let range = range.map_or(0..self.marked.len(), |range| {
            utf8_offset(&self.marked, range.start)..utf8_offset(&self.marked, range.end)
        });
        let start = utf16_len(&self.marked[..range.start]);
        Rc::make_mut(&mut self.marked).replace_range(range, text);
        let inside = |offset: usize| start + utf16_len(&text[..utf8_offset(text, offset)]);
        let end = inside(usize::MAX);
        self.selected = selected.map_or(end..end, |selected| {
            let to = inside(selected.end);
            inside(selected.start).min(to)..to
        });
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, element: Bounds<Pixels>, window: &mut Window, _: &mut Context<TerminalView>) -> Option<Bounds<Pixels>> {
        Some(self.snapshot(window).caret(element, range.start, window))
    }

    fn character_index_for_point(&mut self, _: gpui_kit::Point<Pixels>, _: &mut Window, _: &mut Context<TerminalView>) -> Option<usize> {
        None
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<TerminalView>) -> impl IntoElement {
        if let Some(bounds) = self.bounds {
            if self.frame_pending || self.face.2 != window.scale_factor() {
                self.prepare(bounds, window, cx);
            }
            self.sync_blink(window, cx);
            self.sync_candidate(bounds, window);
            self.draws += 1;
        }
        let surface = div()
            .id(("terminal", cx.entity_id()))
            .role(gpui_kit::Role::Terminal)
            .aria_label(self.title.clone())
            .flex_1()
            .min_h_0()
            .w_full()
            .opacity(if self.dimmed { 0.55 } else { 1. })
            .track_focus(&self.focus)
            .key_context("Terminal")
            .on_action(cx.listener(|v, _: &PreviousPrompt, _, _| {
                if let Some(t) = v.available() {
                    t.jump_prompt(false);
                }
            }))
            .on_action(cx.listener(|v, _: &NextPrompt, _, _| {
                if let Some(t) = v.available() {
                    t.jump_prompt(true);
                }
            }))
            .on_key_down(cx.listener(TerminalView::key_down))
            .on_key_up(cx.listener(|v, e: &KeyUpEvent, _, _| v.return_down &= e.keystroke.key != "enter"))
            .on_any_mouse_down(cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(|v, e: &gpui_kit::MouseMoveEvent, _, _| {
                if e.pressed_button.is_none() {
                    v.mouse_move(e)
                }
            }))
            .on_scroll(cx.listener(Self::wheel))
            .on_drop::<gpui_kit::ExternalPaths>(cx.listener(Self::drop_paths))
            .child(TerminalElement::new(cx.entity()));
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .on_action(cx.listener(|v, _: &Find, w, cx| v.open_search(w, cx)))
            .when(!self.page_search, |e| e.children(self.search_bar()))
            .children(self.drop_banner(cx))
            .child(surface)
            .children(self.context_menu(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{ClipboardRequest, attach, draw, scroll, system, wait_until};
    use gpui_kit::{
        ExternalPaths, FileDropEvent, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, Point, TestAppContext, VisualTestContext, size,
    };
    use rokan_app::app::App as Core;
    use rokan_app::backend::mock::MockScenario;
    use rokan_app::sessions::{SessionStatus, SyncTarget};
    use rokan_term::session::TermSize;
    use std::time::Duration;

    struct Open<'a> {
        store: Entity<Store>,
        core: Arc<Core>,
        session: String,
        view: Entity<TerminalView>,
        pad: f32,
        origin: Point<Pixels>,
        cx: &'a mut VisualTestContext,
    }

    impl Open<'_> {
        fn term(&self) -> Arc<Terminal> {
            self.core.sessions().terminal(&self.session).unwrap()
        }

        fn at(&self, col: u16, row: u16) -> Point<Pixels> {
            self.origin + point(px(self.pad + f32::from(col) * 8. + 1.), px(self.pad + f32::from(row) * 16. + 1.))
        }

        fn drag(&mut self, count: usize, mods: Modifiers, end: (u16, u16)) {
            draw(self.cx);
            let position = self.at(0, 0);
            let end = self.at(end.0, end.1);
            self.cx.simulate_event(MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: count,
                first_mouse: false,
                modifiers: mods,
            });
            if end != position {
                self.cx.simulate_mouse_move(end, MouseButton::Left, mods);
            }
            self.cx.simulate_mouse_up(end, MouseButton::Left, mods);
            draw(self.cx);
        }

        fn windows(&mut self) {
            self.cx
                .update(|_, cx| cx.bind_keys(crate::shortcuts::bindings(&rokan_app::shortcuts::shortcuts_for("windows"), "windows", cx)));
            self.focus();
        }

        fn status(&mut self) -> SessionStatus {
            let (store, session) = (self.store.clone(), self.session.clone());
            status(&store, &session, self.cx)
        }

        fn feed(&mut self, bytes: &str) {
            assert!(self.core.mock_feed(self.session.clone(), bytes.into()));
        }

        fn resize(&mut self, cols: u16, rows: u16) {
            let (width, height) = (f32::from(cols) * 8.0 + 2.0 * self.pad, f32::from(rows) * 16.0 + 2.0 * self.pad);
            self.cx.simulate_resize(size(px(width), px(height)));
            draw(self.cx);
        }

        fn view<R>(&mut self, read: impl FnOnce(&TerminalView) -> R) -> R {
            self.view.read_with(self.cx, |view, _| read(view))
        }

        fn until(&mut self, mut done: impl FnMut(&TerminalView) -> bool) {
            let view = self.view.clone();
            wait_until(self.cx, |cx| view.read_with(cx, |view, _| done(view)));
        }

        fn flood(&mut self) {
            let (generation, flooded) = (self.view(|view| view.drawn_generation()), self.core.mock_flooded());
            assert!(self.core.mock_flood(self.session.clone(), 0));
            let core = self.core.clone();
            self.until(|view| core.mock_flooded() > flooded && view.drawn_generation() > generation);
        }

        fn settled_draws(&mut self) -> u64 {
            self.cx.run_until_parked();
            self.view(|view| view.draws())
        }

        fn focus(&mut self) {
            self.view.update_in(self.cx, |view, window, cx| {
                window.activate_window();
                window.focus(&view.focus, cx);
            });
            draw(self.cx);
        }

        fn sent(&mut self, expected: &[u8]) {
            self.sent_by(self.session.clone(), expected);
        }

        fn sent_by(&mut self, session: String, expected: &[u8]) {
            let (core, mut sent) = (self.core.clone(), Vec::new());
            self.cx.run_until_parked();
            wait_until(self.cx, |_| {
                sent.extend(core.mock_outbound(session.clone()));
                sent.len() >= expected.len()
            });
            assert_eq!(sent, expected);
        }

        fn ime<R>(&mut self, call: impl FnOnce(&mut TerminalView, &mut Window, &mut Context<TerminalView>) -> R) -> R {
            self.view.update_in(self.cx, call)
        }

        fn mark(&mut self, text: &str) {
            self.ime(|view, window, cx| view.replace_and_mark_text_in_range(None, text, None, window, cx));
        }

        fn commit(&mut self, text: &str) {
            self.ime(|view, window, cx| view.replace_text_in_range(None, text, window, cx));
        }

        fn enter(&mut self, is_held: bool) {
            self.cx.simulate_event(KeyDownEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
                is_held,
                prefer_character_input: false,
            });
        }
    }

    fn status(store: &Entity<Store>, session: &str, cx: &mut TestAppContext) -> SessionStatus {
        store.read_with(cx, |store, _| {
            store.sessions().sessions.iter().find(|view| view.id == session).unwrap().status.clone()
        })
    }

    fn open(cx: &mut TestAppContext, ssh: bool) -> Open<'_> {
        cx.executor().allow_parking();
        let store = cx.update(|cx| attach(crate::bridge::Source::Mock(MockScenario::Populated { connections: 3, groups: 1 }), system(), cx));
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.hosts().total == 3 && !store.hosts().loading));
        let core = store.read_with(cx, |store, _| store.core().clone());
        let session = if ssh {
            core.sessions().connect(core.hosts().rows(0, 1).rows[0].id.clone())
        } else {
            core.sessions().open_local()
        };
        wait_until(cx, |cx| status(&store, &session, cx) == SessionStatus::Connected);
        let found = store.read_with(cx, |store, _| store.sessions().sessions.iter().find(|view| view.id == session).unwrap().clone());
        let root = store.clone();
        cx.update(gpui_kit::base::init);
        let (view, cx) = cx.add_window_view(|window, cx| {
            crate::terminal::clipboard::subscribe(&root, window, cx);
            TerminalView::new(root, &found, cx.new(|_| Default::default()), window, cx)
        });
        let pad = pin(&view, cx);
        let mut open = Open {
            store,
            core,
            session,
            view,
            pad,
            origin: Point::default(),
            cx,
        };
        open.resize(80, 24);
        open
    }

    fn pin(view: &Entity<TerminalView>, cx: &mut VisualTestContext) -> f32 {
        view.update(cx, |view, _| {
            view.pin_cell(CellMetrics {
                width: 8.0,
                height: 16.0,
                ascent: 12.0,
                descent: 4.0,
            });
            view.pad()
        })
    }

    fn open_in_shell(cx: &mut TestAppContext) -> Open<'_> {
        use crate::terminal::page::tests::{fixture, ready};
        let (store, page, core, cx) = fixture(cx);
        let session = core.sessions().open_local();
        ready(&page, &session, cx);
        wait_until(cx, |cx| status(&store, &session, cx) == SessionStatus::Connected);
        let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
        let pad = pin(&view, cx);
        cx.simulate_resize(size(px(1200.), px(800.)));
        draw(cx);
        let origin = view.read_with(cx, |v, _| v.bounds().unwrap().origin);
        Open {
            store,
            core,
            session,
            view,
            pad,
            origin,
            cx,
        }
    }

    #[gpui_kit::test]
    fn terminal_font_is_checked_once_per_setting(cx: &mut TestAppContext) {
        FONT_CHECKS.set(0);
        let mut open = open(cx, false);
        let first = open.store.read_with(open.cx, |store, _| store.theme().terminal_family.clone());
        let windows: Vec<_> = (0..2)
            .map(|_| {
                let session = open.core.sessions().open_local();
                let store = open.store.clone();
                wait_until(open.cx, |cx| status(&store, &session, cx) == SessionStatus::Connected);
                let found = store.read_with(open.cx, |store, _| {
                    store.sessions().sessions.iter().find(|view| view.id == session).unwrap().clone()
                });
                open.cx
                    .add_window(|window, cx| TerminalView::new(store, &found, cx.new(|_| Default::default()), window, cx))
            })
            .collect();
        let draw_all = |open: &mut Open| {
            draw(open.cx);
            for window in &windows {
                window.update(open.cx, |_, w, cx| w.draw(cx).clear(cx)).unwrap();
            }
            open.cx.run_until_parked();
        };
        draw_all(&mut open);
        let faces = |open: &mut Open| {
            let mut all = vec![open.view.read_with(open.cx, |view, _| view.face.0.clone())];
            all.extend(windows.iter().map(|window| window.read_with(open.cx, |view, _| view.face.0.clone()).unwrap()));
            all
        };
        assert_eq!(faces(&mut open), [first.clone(), first.clone(), first.clone()]);
        assert_eq!(FONT_CHECKS.get(), 1);
        for (family, checks) in [("Menlo", 2), (first.as_ref(), 3)] {
            futures::executor::block_on(open.core.settings().set_terminal_font(family.into())).unwrap();
            let store = open.store.clone();
            wait_until(open.cx, |cx| store.read_with(cx, |store, _| store.theme().terminal_family == family));
            draw_all(&mut open);
            assert_eq!(faces(&mut open), [family, family, family]);
            assert_eq!(FONT_CHECKS.get(), checks);
        }
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn speculative_layout_does_not_resize_or_consume_frames(cx: &mut TestAppContext) {
        use gpui_kit::Element;
        let mut open = open(cx, false);
        let terminal = open.core.sessions().terminal(&open.session).unwrap();
        let before = (terminal.size(), open.view(TerminalView::draws));
        open.cx.update(|w, cx| {
            let mut element = TerminalElement::new(open.view.clone());
            element.prepaint(None, None, Bounds::default(), &mut (), w, cx);
        });
        assert_eq!((terminal.size(), open.view(TerminalView::draws)), before);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn resize_follows_bounds(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.resize(100, 30);
        let terminal = open.core.sessions().terminal(&open.session).unwrap();
        assert_eq!(
            terminal.size(),
            TermSize {
                cols: 100,
                rows: 30,
                cell_width: 16,
                cell_height: 32
            }
        );
        assert_eq!(open.view(|view| view.grid()), (100, 30));
        assert_eq!(open.view(|view| view.session().to_owned()), open.session);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn draws_only_newer_rows(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.feed("a\r\nb");
        draw(open.cx);
        let shaped = open.view(|view| view.shaped());
        open.feed("\x1b[2;1Hc");
        draw(open.cx);
        assert_eq!(open.view(|view| view.shaped()), shaped + 1);
        assert_eq!(open.view(|view| view.text()).lines().take(2).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(
            open.view(|view| (view.char_at(0, 0), view.char_at(0, 1), view.char_at(5, 0))),
            (Some('a'), Some('c'), Some(' '))
        );
        assert_eq!(open.view(|view| view.cursor_cell()), (1, 1));
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn glyphs_and_underlines_fill_the_grid(cx: &mut TestAppContext) {
        let mut open = open(cx, true);
        open.feed("\x1b[4munderlined");
        open.until(|view| view.text().contains("underlined"));
        draw(open.cx);
        let lefts: Vec<_> = open.view(|view| view.rows.borrow()[0].glyphs[0].iter().map(|glyph| f32::from(glyph.at.x)).collect());
        assert_eq!(lefts, [0., 8., 16., 24., 32., 40., 48., 56., 64., 72.]);
        let widths: Vec<_> = open.cx.update(|w, _| {
            let scale = w.scale_factor();
            w.painted_scene().underlines.iter().map(|line| line.bounds.size.width.0 / scale).collect()
        });
        assert_eq!(widths, [80.]);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn wake_redraws_once(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.feed("\x1b[2 q");
        draw(open.cx);
        let generations = open.view(|view| view.generation_draws());
        let start = std::time::Instant::now();
        for (count, letter) in (1..).zip(["x", "y", "z"]) {
            open.feed(letter);
            open.until(|view| view.text().contains(letter));
            assert!(open.view(|view| view.generation_draws()) >= generations + count);
        }
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "drawn by the session's later quiet notice, not by the wake"
        );
        let draws = open.settled_draws();
        open.cx.executor().advance_clock(Duration::from_secs(5));
        assert_eq!(open.settled_draws(), draws);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn closed_session_keeps_last_rows(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        let terminal = open.core.sessions().terminal(&open.session).unwrap();
        open.feed("abc");
        draw(open.cx);
        open.core.sessions().close_session(open.session.clone());
        draw(open.cx);
        assert_eq!(open.view(|view| view.text()).lines().next(), Some("abc"));
        assert!(terminal.acquire().is_none());

        let baseline = |view: &TerminalView| view.rows.borrow()[0].glyphs[0][0].at.y;
        let before = open.view(baseline);
        futures::executor::block_on(open.core.settings().set_terminal_font_size(20)).unwrap();
        let store = open.store.clone();
        wait_until(open.cx, |cx| store.read_with(cx, |store, _| store.theme().terminal_size == 20.));
        draw(open.cx);
        assert!(open.view(baseline) > before);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn rebind_on_new_generation(cx: &mut TestAppContext) {
        let mut open = open(cx, true);
        let generation = |open: &mut Open| {
            let session = open.session.clone();
            open.store.read_with(open.cx, |store, _| {
                store.sessions().sessions.iter().find(|view| view.id == session).unwrap().generation
            })
        };
        let first = generation(&mut open);
        open.ime(TerminalView::open_search);
        assert!(open.core.mock_exit(open.session.clone()));
        let (store, session) = (open.store.clone(), open.session.clone());
        wait_until(open.cx, |cx| matches!(status(&store, &session, cx), SessionStatus::Exited { .. }));
        open.core.sessions().reconnect(open.session.clone()).unwrap();
        wait_until(open.cx, |cx| status(&store, &session, cx) == SessionStatus::Connected);
        assert_eq!(generation(&mut open), first + 1);
        assert!(open.view(|v| v.search_bar().is_none()));
        assert_eq!(open.status(), SessionStatus::Connected);
        open.feed("new");
        open.until(|view| view.text().contains("new"));
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn resize_during_flood(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.flood();
        for turn in 0..50 {
            if turn % 2 == 0 { open.resize(100, 30) } else { open.resize(61, 17) }
        }
        let terminal = open.core.sessions().terminal(&open.session).unwrap();
        assert_eq!((terminal.size().cols, terminal.size().rows), (61, 17));
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn close_during_flood(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.flood();
        let terminal = open.core.sessions().terminal(&open.session).unwrap();
        open.core.sessions().close_session(open.session.clone());
        let core = open.core.clone();
        open.until(|_| core.mock_floods() == 0);
        draw(open.cx);
        let (draws, last) = (open.settled_draws(), open.view(|view| view.text()));
        assert!(terminal.acquire().is_none());
        assert!(!last.trim().is_empty());
        open.cx.executor().advance_clock(Duration::from_secs(5));
        assert_eq!(open.settled_draws(), draws);
        assert_eq!(open.view(|view| view.text()), last);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn plain_text_reaches_remote(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.cx.simulate_input("ls");
        open.sent(b"ls");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn named_and_control_keys(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.enter(false);
        open.sent(b"\r");
        open.cx.simulate_keystrokes("ctrl-c");
        open.sent(&[0x03]);
        open.cx.simulate_keystrokes("up");
        open.sent(b"\x1b[A");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn held_return_repeats_only_where_it_was_pressed(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.enter(false);
        open.focus();
        open.enter(true);
        open.sent(b"");
        open.enter(false);
        open.enter(true);
        open.sent(b"\r\r");
        open.cx.update(|window, cx| window.blur(cx));
        draw(open.cx);
        open.focus();
        open.enter(true);
        open.sent(b"");
        open.enter(false);
        open.cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        open.enter(true);
        open.cx.simulate_keystrokes("up");
        open.sent(b"\r\x1b[A");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn ime_composition_not_sent(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("ni");
        open.sent(b"");
        assert_eq!(open.view(|view| view.marked().to_owned()), "ni");
        assert_eq!(open.ime(|view, window, cx| view.marked_text_range(window, cx)), Some(0..2));
        open.commit("你");
        open.sent("你".as_bytes());
        assert_eq!(open.view(|view| view.marked().to_owned()), "");
        assert_eq!(open.ime(|view, window, cx| view.marked_text_range(window, cx)), None);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn ime_replaces_part_of_composition(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("nihao");
        assert_eq!(open.ime(|view, window, cx| view.selected_text_range(true, window, cx)).unwrap().range, 5..5);
        open.ime(|view, window, cx| view.replace_and_mark_text_in_range(Some(2..5), "你", Some(1..1), window, cx));
        assert_eq!(open.view(|view| view.marked().to_owned()), "ni你");
        assert_eq!(open.ime(|view, window, cx| view.selected_text_range(true, window, cx)).unwrap().range, 3..3);
        assert_eq!(open.ime(|view, window, cx| view.marked_text_range(window, cx)), Some(0..3));
        open.ime(|view, window, cx| view.unmark_text(window, cx));
        assert_eq!(open.view(|view| view.marked().to_owned()), "");
        open.commit("x");
        open.sent(b"x");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn ime_ranges_are_utf16(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("a😀b");
        assert_eq!(open.ime(|view, window, cx| view.marked_text_range(window, cx)), Some(0..4));
        let mut actual = None;
        assert_eq!(
            open.ime(|view, window, cx| view.text_for_range(1..3, &mut actual, window, cx)).as_deref(),
            Some("😀")
        );
        assert_eq!(actual, Some(1..3));
        assert_eq!(
            open.ime(|view, window, cx| view.text_for_range(0..9, &mut actual, window, cx)).as_deref(),
            Some("a😀b")
        );
        assert_eq!(actual, Some(0..4));
        open.ime(|view, window, cx| view.replace_and_mark_text_in_range(Some(3..4), "c", None, window, cx));
        assert_eq!(open.view(|view| view.marked().to_owned()), "a😀c");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn ime_enter_not_sent_while_composing(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("nihao");
        open.enter(false);
        assert_eq!(open.view(|view| view.marked().to_owned()), "nihao");
        open.commit("你好");
        open.sent("你好".as_bytes());
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn ime_candidate_rect(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.feed("abc");
        draw(open.cx);
        let element = Bounds::new(point(px(10.0), px(20.0)), size(px(800.0), px(600.0)));
        let rect = open.ime(|view, window, cx| view.bounds_for_range(0..0, element, window, cx)).unwrap();
        assert_eq!(rect.origin, point(px(10.0 + open.pad + 24.0), px(20.0 + open.pad)));
        assert_eq!(rect.size, size(px(8.0), px(16.0)));
        assert_eq!(open.ime(|view, window, cx| view.character_index_for_point(rect.origin, window, cx)), None);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn composition_cleared_on_close(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("ni");
        open.core.sessions().close_session(open.session.clone());
        open.until(|view| view.marked().is_empty());
        open.commit("x");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn ime_hostile_ranges(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("a😀b");
        let mut actual = None;
        assert_eq!(
            open.ime(|view, window, cx| view.text_for_range(Range { start: 3, end: 1 }, &mut actual, window, cx)),
            None
        );
        assert_eq!(
            open.ime(|view, window, cx| view.text_for_range(2..4, &mut actual, window, cx)).as_deref(),
            Some("b")
        );
        assert_eq!(actual, Some(3..4));
        open.ime(|view, window, cx| view.replace_and_mark_text_in_range(Some(Range { start: 3, end: 1 }), "x", None, window, cx));
        assert_eq!(open.view(|view| view.marked().to_owned()), "a😀b");
        open.ime(|view, window, cx| view.replace_and_mark_text_in_range(None, "n😀", Some(1..usize::MAX), window, cx));
        assert_eq!(open.ime(|view, window, cx| view.selected_text_range(true, window, cx)).unwrap().range, 1..3);
        open.ime(|view, window, cx| view.replace_and_mark_text_in_range(None, "n😀", Some(Range { start: 2, end: 1 }), window, cx));
        assert_eq!(open.ime(|view, window, cx| view.selected_text_range(true, window, cx)).unwrap().range, 1..1);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn default_background_change_rebuilds_rows(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        let old = open.view(|view| view.background);
        open.feed(&format!(
            "\x1b[38;2;1;2;3;48;2;{};{};{}mab\x1b[K\x1b[0m",
            old >> 16 & 0xff,
            old >> 8 & 0xff,
            old & 0xff
        ));
        draw(open.cx);
        assert!(open.view(|view| view.rows.borrow()[0].model.backgrounds.is_empty()));
        open.feed("\x1b]11;rgb:ff/00/00\x07");
        draw(open.cx);
        assert_eq!(open.view(|view| view.background), 0xff0000);
        let spans = |view: &TerminalView| {
            view.rows.borrow()[0]
                .model
                .backgrounds
                .iter()
                .map(|span| (span.col, span.cells, span.color))
                .collect::<Vec<_>>()
        };
        let cols = open.view(|view| view.grid.0);
        assert_eq!(open.view(spans), [(0, cols, old)]);
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn blur_stops_blink(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.feed("\x1b[1 q");
        draw(open.cx);
        assert!(open.view(|view| view.blink.is_some()));
        open.cx.update(|window, cx| window.blur(cx));
        open.cx.run_until_parked();
        assert!(open.view(|view| view.blink.is_none()));
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn composition_cleared_on_blur(cx: &mut TestAppContext) {
        let mut open = open(cx, false);
        open.focus();
        open.mark("ni");
        open.cx.update(|window, cx| window.blur(cx));
        open.until(|view| view.marked().is_empty());
        open.sent(b"");
        open.core.shutdown();
    }

    #[gpui_kit::test]
    fn click_counts_select(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.feed("abc def");
        for (count, end, expected) in [(1, 2, "ab"), (2, 0, "abc"), (3, 0, "abc def\n")] {
            o.drag(count, Modifiers::default(), (end, 0));
            assert_eq!(o.term().selection_text().as_deref(), Some(expected));
        }
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn alt_drag_selects_block(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.feed("abc\r\ndef");
        o.drag(1, Modifiers::alt(), (2, 1));
        assert_eq!(o.term().selection_text().as_deref(), Some("ab\nde"));
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn mouse_reporting_suppresses_selection(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.feed("\x1b[?1000h\x1b[?1006habc");
        o.drag(1, Modifiers::default(), (2, 0));
        assert_eq!(o.term().selection_text(), None);
        o.sent(b"\x1b[<0;1;1M\x1b[<0;3;1m");
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn ctrl_letters_reach_terminal(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.windows();
        let term = o.term();
        for key in ["w", "d", "l", "k", "b", "t", "n", "f", "j", "c", "v"] {
            let before = term.typed();
            o.cx.simulate_keystrokes(&format!("ctrl-{key}"));
            assert_eq!(term.typed(), before + 1, "{key}");
        }
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn copy_paste_bracketed(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.feed("\x1b[?2004habc");
        o.drag(2, Modifiers::default(), (0, 0));
        for key in ["ctrl-shift-c", "ctrl-insert"] {
            o.cx.simulate_keystrokes(key);
            assert_eq!(o.cx.read_from_clipboard().unwrap().text().as_deref(), Some("abc"));
            assert_eq!(o.term().selection_text().as_deref(), Some("abc"));
        }
        o.cx.simulate_keystrokes("ctrl-c");
        assert_eq!(o.cx.read_from_clipboard().unwrap().text().as_deref(), Some("abc"));
        assert_eq!(o.term().selection_text(), None);
        o.cx.update(|_, cx| crate::ui::clipboard::copy("a\nb".into(), cx));
        o.cx.simulate_keystrokes("ctrl-v");
        o.sent(b"\x16");
        for keys in ["ctrl-shift-v", "shift-insert"] {
            o.cx.simulate_keystrokes(keys);
            o.sent(b"\x1b[200~a\nb\x1b[201~");
        }
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn osc52_gated(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.focus();
        for (enabled, generation, expected) in [(false, 1, None), (true, 2, None), (true, 1, Some("remote"))] {
            futures::executor::block_on(o.core.settings().set_osc52_write(enabled)).unwrap();
            wait_until(o.cx, |cx| o.store.read_with(cx, |s, _| s.settings().osc52_write == enabled));
            o.store.update(o.cx, |_, cx| {
                cx.emit(ClipboardRequest {
                    session: o.session.clone(),
                    generation,
                    text: "remote".into(),
                })
            });
            draw(o.cx);
            assert_eq!(o.cx.read_from_clipboard().and_then(|i| i.text()).as_deref(), expected);
        }
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn link_ctrl_click_policy(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let mut o = open_in_shell(cx);
        o.feed("\x1b]8;;https://example.org\x07abc\x1b]8;;\x07");
        o.drag(1, Modifiers::control(), (1, 0));
        assert_eq!(o.cx.opened_url(), None);
        let at = o.at(0, 0);
        o.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::control());
        o.feed("new frame");
        draw(o.cx);
        o.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::control());
        assert_eq!(o.cx.opened_url(), None);
        for (uri, expected, dialog) in [
            ("invalid", None, false),
            ("https://example.org", Some("https://example.org"), false),
            ("mailto:a@example.org", Some("https://example.org"), true),
        ] {
            o.feed(&format!("\r\x1b]8;;{uri}\x07abc\x1b]8;;\x07"));
            o.drag(1, Modifiers::control(), (0, 0));
            assert_eq!(o.cx.opened_url().as_deref(), expected);
            assert_eq!(o.cx.update(|w, _| w.try_find("dialog-confirm").is_some()), dialog);
            assert!(o.view(|v| v.rows.borrow()[0].model.runs[0].underline.is_some()));
        }
        o.cx.simulate_keystrokes("enter");
        assert_eq!(o.cx.opened_url().as_deref(), Some("mailto:a@example.org"));
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn context_menu_copies_selection(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt;
        let mut o = open(cx, false);
        o.focus();
        o.feed("item");
        o.drag(2, Modifiers::default(), (0, 0));
        let at = o.at(0, 0);
        o.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        o.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        draw(o.cx);
        o.cx.update(|w, _| {
            for id in ["ui-terminal-copy", "ui-terminal-paste"] {
                assert!(w.try_find_by_label(&rokan_app::i18n::t(id)).is_some());
            }
        });
        o.cx.simulate_keystrokes("down enter");
        assert_eq!(o.cx.read_from_clipboard().unwrap().text().as_deref(), Some("item"));
        o.core.shutdown();
    }

    #[cfg(target_os = "linux")]
    #[gpui_kit::test]
    #[allow(clippy::disallowed_methods)]
    fn the_middle_button_pastes_the_selection(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.focus();
        o.feed("item");
        let primary = |cx: &mut VisualTestContext| cx.update(|_, cx| cx.read_from_primary()).and_then(|item| item.text());
        o.drag(1, Modifiers::default(), (0, 0));
        assert_eq!(primary(o.cx), None);
        o.drag(2, Modifiers::default(), (0, 0));
        assert_eq!(primary(o.cx).as_deref(), Some("item"));
        assert!(o.cx.read_from_clipboard().is_none());

        let at = o.at(0, 0);
        let middle = |cx: &mut VisualTestContext, mods| {
            cx.simulate_mouse_down(at, MouseButton::Middle, mods);
            cx.simulate_mouse_up(at, MouseButton::Middle, mods);
        };
        middle(o.cx, Modifiers::default());
        o.sent(b"item");
        o.feed("\x1b[?1000h\x1b[?1006h");
        middle(o.cx, Modifiers::default());
        o.sent(b"\x1b[<1;1;1M\x1b[<1;1;1m");
        middle(o.cx, Modifiers::shift());
        o.sent(b"item");
        o.drag(2, Modifiers::default(), (0, 0));
        o.sent(b"\x1b[<0;1;1M\x1b[<0;1;1m");

        let bytes = include_bytes!("../../../apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon_128x128.png");
        let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, bytes.to_vec());
        o.cx.update(|_, cx| cx.write_to_primary(gpui_kit::ClipboardItem::new_image(&image)));
        middle(o.cx, Modifiers::shift());
        assert_eq!(o.view(|v| v.drops.clone()).read_with(o.cx, |d, _| d.sending), 0);
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn search_highlights_and_steps(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.feed("one one one");
        o.windows();
        o.cx.simulate_keystrokes("ctrl-shift-f");
        draw(o.cx);
        o.cx.simulate_input("one");
        draw(o.cx);
        assert!(o.view(|v| v.rows.borrow()[0].model.backgrounds.iter().filter(|span| span.color == grid::MATCH).count() == 3));
        for (key, pos) in [("enter", 3), ("enter", 2), ("shift-enter", 3)] {
            o.cx.simulate_keystrokes(key);
            assert_eq!(o.term().search_position(), Some((pos, 3)));
            draw(o.cx);
            assert!(o.view(|v| v.rows.borrow()[0].model.backgrounds.iter().any(|span| span.color == grid::FOCUSED)));
        }
        for (suffix, error) in [("x", "ui-search-no-match"), ("[", "ui-search-invalid")] {
            o.cx.simulate_input(suffix);
            o.cx.simulate_keystrokes("enter");
            draw(o.cx);
            o.cx.update(|w, _| {
                use gpui_kit::test::TestQueryExt;
                assert!(w.try_find_by_label(&rokan_app::i18n::t(error)).is_some());
            });
        }
        o.cx.simulate_keystrokes("escape");
        assert!(o.view(|v| v.search_bar().is_none()));
        assert_eq!(o.term().search_position(), None);
        o.ime(TerminalView::open_search);
        o.core.sessions().open_local();
        o.until(|view| view.search_bar().is_none());
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn wheel_accumulates_fractions(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.resize(20, 2);
        o.feed("a\r\nb\r\nc");
        draw(o.cx);
        let at = o.at(0, 0);
        for expected in ['b', 'a'] {
            scroll(o.cx, at, 0., 8.);
            assert_eq!(o.view(|v| v.char_at(0, 0)), Some(expected));
        }
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn prompt_jump(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.windows();
        o.resize(20, 2);
        o.feed("\x1b]133;A\x07p$ run\r\nb\r\nc");
        for (key, expected) in [("ctrl-shift-up", 'p'), ("ctrl-shift-down", 'b')] {
            o.cx.simulate_keystrokes(key);
            draw(o.cx);
            assert_eq!(o.view(|v| v.char_at(0, 0)), Some(expected));
        }
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn focus_reports_to_terminal(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        o.feed("\x1b[?1004h");
        o.focus();
        o.sent(b"\x1b[I");
        o.cx.update(|w, cx| w.blur(cx));
        o.sent(b"\x1b[O");
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn sync_broadcasts_typing(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        let sessions = o.core.sessions();
        let other = sessions.open_local();
        wait_until(o.cx, |cx| status(&o.store, &other, cx) == SessionStatus::Connected);
        assert!(
            sessions.set_sync_targets(
                sessions
                    .state()
                    .sessions
                    .into_iter()
                    .map(|s| (
                        s.id,
                        SyncTarget {
                            generation: s.generation,
                            epoch: s.epoch
                        }
                    ))
                    .collect()
            )
        );
        o.focus();
        o.feed("\x1b[?1h");
        o.cx.simulate_keystrokes("up");
        o.commit("你");
        o.sent("\x1bOA你".as_bytes());
        o.sent_by(other.clone(), "\x1b[A你".as_bytes());
        o.cx.update(|_, cx| crate::ui::clipboard::copy("a\nb".into(), cx));
        o.feed("\x1b[?2004h");
        o.cx.simulate_keystrokes("ctrl-shift-v");
        o.sent(b"\x1b[200~a\nb\x1b[201~");
        o.sent_by(other, b"a\rb");
        o.core.shutdown();
    }

    #[gpui_kit::test]
    fn drop_paths_into_local_session(cx: &mut TestAppContext) {
        let mut o = open(cx, false);
        let position = o.at(0, 0);
        let path = std::env::temp_dir().join("a b");
        let expected = super::super::drops::local(vec![path.display().to_string()], rokan_app::settings::LocalShell::Auto, cfg!(windows)).unwrap();
        o.cx.simulate_event(FileDropEvent::Entered {
            position,
            paths: ExternalPaths([path].into_iter().collect()),
        });
        o.cx.simulate_event(FileDropEvent::Submit { position });
        o.sent(expected.as_bytes());
        o.core.shutdown();
    }
}
