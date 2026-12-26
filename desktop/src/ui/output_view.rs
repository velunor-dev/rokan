//! Mirrors DiagnosticOutput and ContainerConsole. The owner publishes changes.
//! Only newly inserted lines and keyword changes compute highlights.
use super::*;
use gpui_kit::{Div, HighlightStyle, ScrollStrategy, StyledText, UniformListScrollHandle};
use rokan_app::i18n::t;
use std::{cell::RefCell, collections::VecDeque, ops::Range, rc::Rc};
pub fn rows<R: IntoElement>(
    id: impl Into<ElementId>,
    count: usize,
    scroll: &UniformListScrollHandle,
    follow: bool,
    render: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<R> + 'static,
) -> impl IntoElement {
    if follow && count > 0 {
        scroll.scroll_to_item(count - 1, ScrollStrategy::Bottom)
    }
    uniform_list(id, count, render).handle(scroll).size_full()
}
struct Line {
    text: SharedString,
    matches: Vec<Range<usize>>,
}
impl Line {
    fn new(text: String, keyword: &str) -> Self {
        let mut row = Self {
            text: text.into(),
            matches: Vec::new(),
        };
        row.search(keyword);
        row
    }
    fn search(&mut self, keyword: &str) {
        self.matches.clear();
        if !keyword.is_empty() {
            self.matches.extend(self.text.match_indices(keyword).map(|(i, _)| i..i + keyword.len()))
        }
    }
}
pub struct OutputView {
    lines: Rc<RefCell<VecDeque<Line>>>,
    keyword: String,
    limit: usize,
    pub scroll: UniformListScrollHandle,
    #[cfg(test)]
    scanned: usize,
}
impl OutputView {
    pub fn new(limit: usize) -> Self {
        Self {
            lines: Default::default(),
            keyword: String::new(),
            limit,
            scroll: UniformListScrollHandle::new(),
            #[cfg(test)]
            scanned: 0,
        }
    }
    pub fn keyword(&mut self, q: &str) {
        if self.keyword == q {
            return;
        }
        self.keyword.clear();
        self.keyword.push_str(q);
        for l in self.lines.borrow_mut().iter_mut() {
            l.search(q);
            #[cfg(test)]
            {
                self.scanned += 1;
            }
        }
    }
    fn line(&mut self, text: String) -> Line {
        #[cfg(test)]
        {
            self.scanned += 1;
        }
        Line::new(text, &self.keyword)
    }
    #[cfg(test)]
    pub(super) fn scans(&self) -> usize {
        self.scanned
    }
    pub fn append(&mut self, text: String, follow: bool) {
        let line = self.line(text);
        let mut rows = self.lines.borrow_mut();
        rows.push_back(line);
        if rows.len() > self.limit {
            rows.pop_front();
            if !follow {
                shift(&self.scroll, -1.)
            }
        }
        if follow && !rows.is_empty() {
            self.scroll.scroll_to_item(rows.len() - 1, ScrollStrategy::Bottom)
        }
    }
    pub fn prepend(&mut self, lines: impl IntoIterator<Item = String, IntoIter: DoubleEndedIterator>) {
        let mut added = 0;
        for text in lines.into_iter().rev().take(self.limit) {
            let row = self.line(text);
            self.lines.borrow_mut().push_front(row);
            added += 1;
        }
        self.lines.borrow_mut().truncate(self.limit);
        shift(&self.scroll, added as f32)
    }
    pub(crate) fn text(&self) -> String {
        self.lines.borrow().iter().map(|line| line.text.as_ref()).collect::<Vec<&str>>().join("\n")
    }
    #[cfg(test)]
    pub(crate) fn highlights(&self, i: usize) -> Vec<Range<usize>> {
        self.lines.borrow()[i].matches.clone()
    }
    pub fn view(&self, id: impl Into<ElementId>, t: &Theme) -> Div {
        self.selected_view(id, None, t)
    }
    pub(crate) fn selected_view(&self, id: impl Into<ElementId>, selected: Option<usize>, t: &Theme) -> Div {
        let lines = self.lines.clone();
        let n = lines.borrow().len();
        let height = px(t.metrics.h20);
        let bg = t.color(SelectionRow);
        let hit = HighlightStyle {
            background_color: Some(gpui_kit::yellow()),
            color: Some(gpui_kit::black()),
            ..Default::default()
        };
        div()
            .size_full()
            .bg(t.color(Terminal))
            .font_family(t.terminal_family.clone())
            .text_size(px(t.metrics.caption))
            .text_color(t.color(Text))
            .child(rows(id, n, &self.scroll, false, move |range, _, _| {
                let lines = lines.borrow();
                range
                    .filter_map(|i| lines.get(i).map(|line| (i, line)))
                    .map(|(i, line)| {
                        let label = StyledText::new(line.text.clone()).with_highlights(line.matches.iter().map(|r| (r.clone(), hit)));
                        div()
                            .h(height)
                            .line_height(height)
                            .whitespace_nowrap()
                            .when(selected == Some(i), |d| d.bg(bg))
                            .child(label)
                    })
                    .collect()
            }))
    }
}
#[derive(IntoElement)]
struct Diagnostic {
    id: &'static str,
    content: Div,
    toggle: base::Button,
    title: SharedString,
    caret: super::Caret,
}
pub fn diagnostic(id: &'static str, text: impl Into<SharedString>, theme: &Theme) -> impl IntoElement {
    let title: SharedString = t("ui-sec-output").into();
    let text = text.into();
    let toggle = control(id, title.clone(), theme).h(px(theme.metrics.h28)).gap(px(theme.metrics.spacing[1]));
    let content = output_text((ElementId::from(id), "copy"), text, theme);
    Diagnostic {
        id,
        content,
        toggle,
        title,
        caret: caret(false, theme.metrics.icon_small, theme.color(Icon), theme),
    }
}
impl RenderOnce for Diagnostic {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = w.use_keyed_state(self.id, cx, |_, _| false);
        let open = *state.read(cx);
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(
                self.toggle
                    .aria_expanded(open)
                    .child(self.caret.open(open))
                    .child(self.title)
                    .on_click(move |_, w, cx| {
                        state.update(cx, |v, _| *v = !*v);
                        w.refresh()
                    }),
            )
            .when(open, |e| e.child(self.content))
    }
}
pub(crate) fn shift(handle: &UniformListScrollHandle, count: f32) {
    let mut scroll = handle.0.borrow_mut();
    if let Some(row) = scroll.base_handle.bounds_for_item(0) {
        scroll.deferred_scroll_to_item = None;
        let mut pos = scroll.base_handle.offset();
        pos.y -= row.size.height * count;
        scroll.base_handle.set_offset(pos)
    }
}
