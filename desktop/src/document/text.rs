//! Fills the editor. The text of a file arrives in pieces, is read-only until the last one, and leaves no undo steps. A
//! new revision starts over and gets the selection and scroll position back at its end.
//!
//! Of a file that is too large for that, parts are held next to each other. The one above or below is fetched once less
//! than two screens are left. From `PARTS` on the one at the other end goes, unless its lines are so long that it is less
//! than two screens away itself; at `MOST` it only has to stay the farther end once it is gone, which keeps the two ends
//! from being fetched in turns. The fetch is dropped, which stops it, when the view leaves that edge first. A read error
//! ends the fetching until the user tries again. `seek` is the one search or jump that runs: starting another drops it,
//! answer included. A lock ends everything that runs; what is missing at the place shown is fetched again after it.
//!
//! A jump to a known offset takes the text before it and the text from it on, so its place is the length of the former
//! in any encoding. A percentage has no exact place.
//!
//! The editor reports the changes made here like typed ones, only later, so `own` counts those still to come.
//! `follow` runs after each draw, when the editor knows which rows it shows.
//! shortcut: where one screen shows nearly all of `MOST` parts, what follows is not shown; load by columns if files with
//! such lines turn up.
use super::window::{Body, DocumentWindow};
use crate::lock::Guard;
use gpui_kit::{App, Context, Pixels, Point, Task, Window, base::input::RopeExt as _};
use rokan_app::{
    app::AppError,
    documents::{DocumentPart, DocumentStatus, FoundText, PartAt},
    i18n::t,
};
use std::{collections::VecDeque, ops::Range, time::Duration};

pub(super) const PARTS: usize = 16;
const MOST: usize = if cfg!(test) { 32 } else { 100 }; // as much as a file loaded whole; less keeps the tests quick
const REST: Duration = Duration::from_millis(300);

type Selections = Vec<(Range<usize>, bool)>;

#[derive(Default)]
pub(super) struct Loaded {
    pub(super) revision: u64,
    pieces: u32,
    kept: Option<(Selections, Point<Pixels>)>,
    pub(super) own: usize,
    pub(super) parts: VecDeque<Held>,
    pub(super) above: Option<u64>,
    head: bool,
    tail: bool,
    paging: Option<(bool, Task<()>)>,
    counting: Option<Task<()>>,
    pub(super) seek: Option<Task<()>>,
    pub(super) found: Option<(String, FoundText)>,
    reveal: Option<Range<usize>>,
    pub(super) position: u64,
}

pub(super) struct Held {
    pub(super) start: u64,
    pub(super) end: u64,
    pub(super) len: usize,
    lines: usize,
}

impl Held {
    fn new(part: &DocumentPart) -> Self {
        Self {
            start: part.start,
            end: part.end,
            len: part.text.len(),
            lines: part.text.bytes().filter(|byte| *byte == b'\n').count(),
        }
    }

    // Exact where text and file take the same bytes, near enough to tell the place elsewhere.
    fn at(&self, offset: u64) -> usize {
        let (at, size) = (offset.saturating_sub(self.start), (self.end - self.start).max(1));
        (at as u128 * self.len as u128 / size as u128) as usize
    }
}

pub(super) enum Seek {
    Part(PartAt),
    Line(String),
    Find { query: String, from: u64, forward: bool },
}

enum Sought {
    Here(Range<usize>, FoundText),
    There(Vec<DocumentPart>, Range<usize>, Option<FoundText>),
    Nothing,
}

struct Edit {
    range: Range<usize>,
    text: String,
    above: bool,
}

impl DocumentWindow {
    pub(super) fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let revision = self.state.revision;
        if !self.state.editable {
            self.editor.update(cx, |e, cx| e.set_readonly(true, cx))
        }
        if matches!(self.state.status, DocumentStatus::Failed { .. } | DocumentStatus::Binary) {
            if self.loaded.revision != revision || self.loaded.pieces > 0 || !self.loaded.parts.is_empty() {
                self.restart(revision, String::new(), w, cx)
            }
            return;
        }
        if self.state.partial {
            if self.loaded.revision != revision || self.loaded.pieces > 0 {
                self.restart(revision, String::new(), w, cx)
            }
            if self.loaded.parts.is_empty() && self.loaded.seek.is_none() && self.problem.is_none() {
                self.seek(Seek::Part(PartAt::From { offset: 0 }), w, cx)
            }
            return;
        }
        while let Some(piece) = self.document.text(self.loaded.revision, self.loaded.pieces) {
            if piece.revision != self.loaded.revision || self.loaded.pieces == 0 {
                self.restart(piece.revision, piece.text, w, cx)
            } else {
                let end = self.editor.read(cx).text().len();
                let edit = Edit {
                    range: end..end,
                    text: piece.text,
                    above: false,
                };
                self.splice([edit], w, cx)
            }
            self.loaded.pieces += 1;
        }
        let whole = self.loaded.revision == revision && self.loaded.pieces == self.state.pieces;
        if whole && self.state.status == DocumentStatus::Ready {
            let (kept, editable) = (self.loaded.kept.take(), self.state.editable);
            self.editor.update(cx, |e, cx| {
                if let Some((selections, scroll)) = kept {
                    e.set_selections(selections, cx);
                    e.set_scroll_offset(scroll, cx)
                }
                e.set_readonly(!editable, cx)
            })
        }
    }

    fn restart(&mut self, revision: u64, text: String, w: &mut Window, cx: &mut Context<Self>) {
        let old = std::mem::take(&mut self.loaded);
        self.problem = None;
        self.loaded = Loaded {
            revision,
            own: old.own,
            kept: old.kept.or_else(|| {
                let e = self.editor.read(cx);
                (old.pieces > 0 && !text.is_empty()).then(|| (e.selections(), e.scroll_offset()))
            }),
            ..Loaded::default()
        };
        self.fill(text, w, cx)
    }

    fn fill(&mut self, text: String, w: &mut Window, cx: &mut Context<Self>) {
        #[allow(clippy::disallowed_methods)]
        self.editor.update(cx, |e, cx| {
            e.set_readonly(true, cx);
            e.set_value(text, w, cx)
        });
        self.paint.borrow_mut().reset(self.document.syntax(false))
    }

    // Typing over a selection is a step of its own already.
    pub(super) fn end_undo_step(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            if e.selected_range().is_empty() {
                e.unselect(w, cx)
            }
        })
    }

    fn splice(&mut self, edits: impl IntoIterator<Item = Edit>, w: &mut Window, cx: &mut Context<Self>) {
        let mut own = 0;
        self.editor.update(cx, |e, cx| {
            let (mut selections, x, mut y) = (e.selections(), e.scroll_offset().x, e.scroll_y_f64());
            let line = e.line_height().map_or(0., |line| f64::from(f32::from(line)));
            for Edit { range, text, above } in edits {
                let (rows, len) = (e.display_map().display_row_count() as f64, text.len());
                e.set_selected_range(range.clone(), cx);
                e.replace(text, w, cx);
                own += 1;
                if above {
                    y -= (e.display_map().display_row_count() as f64 - rows) * line
                }
                let moved = |at: usize| {
                    if at >= range.end && (above || at > range.end) {
                        at - range.len() + len
                    } else {
                        at.min(range.start)
                    }
                };
                for (selection, _) in &mut selections {
                    *selection = moved(selection.start)..moved(selection.end)
                }
            }
            e.set_selections(selections, cx);
            e.set_scroll_offset(gpui_kit::point(x, gpui_kit::px(y as f32)), cx);
            e.set_scroll_y_f64(y, cx)
        });
        self.loaded.own += own
    }

    pub(super) fn follow(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.body != Body::Text {
            return;
        }
        let Some(rows) = self.editor.read(cx).visible_row_range() else { return };
        if let Some(range) = self.loaded.reveal.take() {
            self.editor.update(cx, |e, cx| e.set_selected_range(range, cx))
        }
        self.colour(rows.clone(), cx);
        if !self.state.partial || self.loaded.parts.is_empty() {
            return;
        }
        let text = self.editor.read(cx).text();
        let position = match rows.end >= text.lines_len() && self.loaded.tail {
            true => self.state.size,
            false => self.file_offset(text.line_start_offset(rows.start), false),
        };
        if self.loaded.position != position {
            self.loaded.position = position;
            cx.notify()
        }
        self.page(rows, w, cx);
        self.count(w, cx)
    }

    fn page(&mut self, rows: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let (near, lines) = (2 * rows.len(), self.editor.read(cx).text().lines_len());
        let held = &self.loaded;
        let (Some(first), Some(last)) = (held.parts.front(), held.parts.back()) else {
            return;
        };
        if self.problem.is_some() {
            return;
        }
        let room = held.parts.len() < MOST;
        let above = !held.head && rows.start < near && (room || self.spare(true, cx));
        let below = !held.tail && lines < rows.end + near && (room || self.spare(false, cx));
        let [before, from] = [PartAt::Before { offset: first.start }, PartAt::From { offset: last.end }];
        if held.paging.as_ref().is_some_and(|(up, _)| if *up { above } else { below }) {
            return;
        }
        self.loaded.paging = None;
        let at = match (above, below) {
            (true, _) => before,
            (_, true) => from,
            _ => return,
        };
        let (document, guard) = (self.document.clone(), Guard::new(self.store.read(cx)));
        let paging = cx.spawn_in(w, async move |this, cx| {
            let part = document.part(at).await;
            guard.apply_in(&this, cx, |s, w, cx| {
                s.loaded.paging = None;
                match part {
                    Ok(part) => s.join(part, above, w, cx),
                    Err(error) => s.fail(error),
                }
                cx.notify()
            });
        });
        self.loaded.paging = Some((above, paging))
    }

    // Whether the part at the other end can go.
    fn spare(&self, above: bool, cx: &App) -> bool {
        let e = self.editor.read(cx);
        let Some(rows) = e.visible_row_range() else { return false };
        let held = &self.loaded.parts;
        let (over, under) = (rows.start, e.text().lines_len().saturating_sub(rows.end));
        let (here, there, part) = if above { (over, under, held.back()) } else { (under, over, held.front()) };
        let least = if held.len() < MOST { 2 * rows.len() } else { here };
        part.is_some_and(|part| part.lines + least < there)
    }

    fn join(&mut self, part: DocumentPart, above: bool, w: &mut Window, cx: &mut Context<Self>) {
        let drops = self.loaded.parts.len() >= PARTS && self.spare(above, cx);
        let held = &mut self.loaded;
        if part.text.is_empty() {
            if above {
                (held.head, held.above) = (true, Some(0))
            } else {
                held.tail = true
            }
            return;
        }
        let (added, len) = (Held::new(&part), self.editor.read(cx).text().len());
        let mut edits = Vec::with_capacity(2);
        if above {
            held.above = held.above.map(|lines| lines.saturating_sub(added.lines as u64));
            if let Some(gone) = held.parts.pop_back_if(|_| drops) {
                held.tail = false;
                edits.push(Edit {
                    range: len - gone.len..len,
                    text: String::new(),
                    above: false,
                })
            }
            held.parts.push_front(added);
            edits.push(Edit {
                range: 0..0,
                text: part.text,
                above,
            })
        } else {
            edits.push(Edit {
                range: len..len,
                text: part.text,
                above,
            });
            held.parts.push_back(added);
            if let Some(gone) = held.parts.pop_front_if(|_| drops) {
                held.head = false;
                held.above = held.above.map(|lines| lines + gone.lines as u64);
                edits.push(Edit {
                    range: 0..gone.len,
                    text: String::new(),
                    above: true,
                })
            }
        }
        self.splice(edits, w, cx);
        self.paint.borrow_mut().renew(self.document.syntax(false))
    }

    // `counting` stays once the host has said that it cannot count, until the next jump.
    fn count(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.loaded.above.is_some() || self.loaded.counting.is_some() {
            return;
        }
        let (document, guard) = (self.document.clone(), Guard::new(self.store.read(cx)));
        self.loaded.counting = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let Ok(Some(start)) = this.update(cx, |s, _| s.loaded.parts.front().map(|part| part.start)) else {
                return;
            };
            let Some(line) = document.line_at(start).await else { return };
            guard.apply_in(&this, cx, |s, _, cx| {
                let held = &mut s.loaded;
                if held.parts.iter().any(|part| part.start == start) {
                    let before = held.parts.iter().take_while(|part| part.start != start).map(|part| part.lines as u64);
                    held.above = Some((line - 1).saturating_sub(before.sum()))
                } else {
                    held.counting = None
                }
                cx.notify()
            });
        }))
    }

    pub(super) fn seek(&mut self, seek: Seek, w: &mut Window, cx: &mut Context<Self>) {
        let (document, guard) = (self.document.clone(), Guard::new(self.store.read(cx)));
        self.loaded.seek = Some(cx.spawn_in(w, async move |this, cx| {
            let sought = async {
                let (offset, found) = match &seek {
                    Seek::Part(at) => {
                        let part = document.part(*at).await?;
                        let at = if matches!(at, PartAt::Before { .. }) { part.text.len() } else { 0 };
                        return Ok(Sought::There(vec![part], at..at, None));
                    }
                    Seek::Line(target) => {
                        let offset = document.locate(target.clone()).await?;
                        if target.trim_end().ends_with(['%', '％']) {
                            let part = document.part(PartAt::Around { offset }).await?;
                            let at = part.text.floor_char_boundary(Held::new(&part).at(offset));
                            return Ok(Sought::There(vec![part], at..at, None));
                        }
                        (offset, None)
                    }
                    Seek::Find { query, from, forward } => {
                        let Some(found) = document.find(query.clone(), *from, *forward).await? else {
                            return Ok(Sought::Nothing);
                        };
                        if let Ok(Some(at)) = this.update(cx, |s, _| s.held(&found)) {
                            return Ok(Sought::Here(at..at + query.len(), found));
                        }
                        (found.start, Some((found, query.len())))
                    }
                };
                let (before, from) = (document.part(PartAt::Before { offset }), document.part(PartAt::From { offset }));
                let (before, from) = futures::try_join!(before, from)?;
                let (at, len) = (before.text.len(), found.map_or(0, |(_, len)| from.text.floor_char_boundary(len)));
                Ok::<_, AppError>(Sought::There(vec![before, from], at..at + len, found.map(|(found, _)| found)))
            }
            .await;
            guard.apply_in(&this, cx, |s, w, cx| {
                s.loaded.seek = None;
                let last = |found| match &seek {
                    Seek::Find { query, .. } => Some((query.clone(), found)),
                    _ => None,
                };
                match sought {
                    Ok(Sought::There(parts, range, found)) => {
                        s.loaded.found = found.and_then(last);
                        s.show(parts, range, w, cx);
                        if matches!(seek, Seek::Line(_)) {
                            s.close_panel(w, cx)
                        }
                    }
                    Ok(Sought::Here(range, found)) => {
                        s.loaded.found = last(found);
                        s.editor.update(cx, |e, cx| e.set_selected_range(range, cx))
                    }
                    Ok(Sought::Nothing) => s.refuse(t("ui-search-no-match"), cx),
                    Err(error) if matches!(seek, Seek::Part(_)) => s.fail(error),
                    Err(error) => s.refuse(error.to_string(), cx),
                }
                cx.notify()
            });
        }));
        cx.notify()
    }

    fn show(&mut self, parts: Vec<DocumentPart>, range: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let held = &mut self.loaded;
        (held.paging, held.counting) = (None, None);
        (held.head, held.tail) = (parts[0].start == 0, parts.len() > 1 && parts[1].text.is_empty());
        held.above = held.head.then_some(0);
        held.parts = parts.iter().map(Held::new).filter(|part| part.len > 0).collect();
        self.fill(parts.into_iter().map(|part| part.text).collect(), w, cx);
        self.jump(range, cx)
    }

    pub(super) fn jump(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            let row = e.display_map().buffer_line_to_display_row(e.text().offset_to_point(range.start).row);
            let shown = e.visible_row_range().map_or(0, |rows| rows.len());
            let above = if range.is_empty() { 0 } else { shown / 3 };
            let line = e.line_height().map_or(0., |line| f64::from(f32::from(line)));
            e.set_selected_range(range.clone(), cx);
            e.set_scroll_y_f64(-(row.saturating_sub(above) as f64) * line, cx)
        });
        self.loaded.reveal = Some(range);
        cx.notify()
    }

    // In other encodings, and where bytes were bad, an offset in the text is not one in the file.
    fn exact(&self, part: &Held) -> bool {
        self.state.encoding == "UTF-8" && part.len as u64 == part.end - part.start
    }

    // Where a match lies in the parts shown.
    fn held(&self, found: &FoundText) -> Option<usize> {
        let mut before = 0;
        for part in &self.loaded.parts {
            if (part.start..part.end).contains(&found.start) {
                return self.exact(part).then(|| before + (found.start - part.start) as usize);
            }
            before += part.len
        }
        None
    }

    // Where a search starts: the top of the screen, or of its part if the place in there is not known.
    pub(super) fn shown_from(&self, cx: &App) -> u64 {
        let e = self.editor.read(cx);
        self.file_offset(e.visible_row_range().map_or(0, |rows| e.text().line_start_offset(rows.start)), true)
    }

    fn file_offset(&self, mut at: usize, exact: bool) -> u64 {
        for part in &self.loaded.parts {
            if at < part.len {
                let at = if exact && !self.exact(part) { 0 } else { at };
                return part.start + (at as u128 * (part.end - part.start) as u128 / part.len as u128) as u64;
            }
            at -= part.len
        }
        self.loaded.parts.back().map_or(0, |part| part.end)
    }

    // A file that shrank fails as a whole, which the page says already.
    fn fail(&mut self, error: AppError) {
        if self.document.state().status == DocumentStatus::Ready {
            self.problem = Some(error.to_string())
        }
    }

    pub(super) fn unlocked(&mut self) {
        let held = &mut self.loaded;
        (held.paging, held.counting, held.seek) = (None, None, None);
        self.problem = None
    }

    pub(super) fn at_edge(&self, end: bool) -> bool {
        if end { self.loaded.tail } else { self.loaded.head }
    }
}
