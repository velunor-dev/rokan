//! Colours for the lines on screen and `AROUND` lines on either side, parsed on a background thread. The editor asks for
//! the runs of a line on every layout, so `styles` only looks them up. An edit moves them at once and they are parsed
//! again; a result that an edit overtook is dropped. One parse runs at a time, so that typing does not starve it.
use super::window::DocumentWindow;
use gpui_kit::{
    AppContext as _, Context, HighlightStyle, Hsla, SharedString, Task, Window,
    base::input::{EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope, RopeExt as _},
};
use rokan_app::documents::{Syntax, SyntaxStart};
use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

const AROUND: usize = 200;

type Span = (Range<usize>, u8);

#[derive(Default)]
pub(super) struct Paint {
    pub(super) syntax: Option<Arc<Syntax>>,
    pub(super) palette: [Hsla; 16],
    pub(super) spans: Vec<Span>,
    lines: Range<usize>,
    version: u64,
    painted: u64,
    task: Option<Task<()>>,
}

impl Paint {
    pub(super) fn reset(&mut self, syntax: Option<Arc<Syntax>>) {
        self.spans.clear();
        self.task = None;
        self.renew(syntax)
    }

    pub(super) fn renew(&mut self, syntax: Option<Arc<Syntax>>) {
        self.syntax = syntax;
        self.version += 1;
    }

    pub(super) fn edit(&mut self, edit: &InputEdit) {
        let (start, old, new) = (edit.start_byte, edit.old_end_byte, edit.new_end_byte);
        self.version += 1;
        if let Some(syntax) = &self.syntax {
            syntax.edited(edit.start_position.row as u32)
        }
        self.spans.retain_mut(|(range, _)| {
            let moved = |at: usize, inside: usize| match at {
                at if at >= old => at - old + new,
                at if at > start => inside,
                at => at,
            };
            *range = moved(range.start, new)..moved(range.end, start);
            range.start < range.end
        });
    }
}

// `start` is taken together with `text`: it tells which edits the text has.
pub(super) fn spans(syntax: &Syntax, start: SyntaxStart, text: &Rope, lines: Range<usize>) -> Vec<Span> {
    let part = text
        .slice(text.line_start_offset(start.line as usize)..text.line_end_offset(lines.end - 1))
        .to_string();
    let spans = syntax.spans(start, part, lines.start as u32).into_iter();
    spans
        .map(|span| {
            let line = text.line_start_offset(span.line as usize);
            (line + span.start as usize..line + span.end as usize, span.color)
        })
        .collect()
}

pub(super) struct Highlighter(pub(super) Rc<RefCell<Paint>>);

impl InputHighlighter for Highlighter {
    fn language(&self) -> SharedString {
        "document".into()
    }

    fn update(&mut self, edit: Option<InputEdit>, _: &Rope, _: bool, _: &mut Window, _: &mut Context<EditorState>) {
        if let Some(edit) = edit.filter(|edit| edit.start_byte < edit.old_end_byte.max(edit.new_end_byte)) {
            self.0.borrow_mut().edit(&edit)
        }
    }

    fn styles(&self, range: &Range<usize>, _: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        let paint = self.0.borrow();
        let first = paint.spans.partition_point(|(span, _)| span.end <= range.start);
        let (mut runs, mut at) = (Vec::new(), range.start);
        for (span, color) in paint.spans[first..].iter().take_while(|(span, _)| span.start < range.end) {
            let (start, end) = (span.start.max(range.start), span.end.min(range.end));
            if at < start {
                runs.push((at..start, HighlightStyle::default()))
            }
            let color = Some(paint.palette[*color as usize]);
            runs.push((start..end, HighlightStyle { color, ..Default::default() }));
            at = end
        }
        if at < range.end {
            runs.push((at..range.end, HighlightStyle::default()))
        }
        runs
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        vec![]
    }
}

impl DocumentWindow {
    pub(super) fn colour(&mut self, rows: Range<usize>, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text();
        let mut paint = self.paint.borrow_mut();
        let Some(syntax) = paint.syntax.clone().filter(|_| paint.task.is_none()) else {
            return;
        };
        let count = text.lines_len();
        let around = |lines| rows.start.saturating_sub(lines)..(rows.end + lines).min(count);
        let needed = around(AROUND / 2);
        if paint.painted == paint.version && paint.lines.start <= needed.start && needed.end <= paint.lines.end {
            return;
        }
        let (lines, version, text) = (around(AROUND), paint.version, text.clone());
        let start = syntax.start(lines.start as u32);
        paint.task = Some(cx.spawn(async move |this, cx| {
            let parsed = lines.clone();
            let spans = cx.background_spawn(async move { spans(&syntax, start, &text, parsed) }).await;
            let _ = this.update(cx, |s, cx| {
                let mut paint = s.paint.borrow_mut();
                paint.task = None;
                if paint.version == version {
                    (paint.spans, paint.lines, paint.painted) = (spans, lines, version);
                    s.editor.update(cx, |_, cx| cx.notify())
                }
                cx.notify()
            });
        }));
    }
}
