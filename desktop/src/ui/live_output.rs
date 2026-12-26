//! The output of a running job, wrapped, one list item per line, so a new chunk lays out only what it adds.
//! It follows the end until the user scrolls up, and again once they reach the end. The list is top-aligned and follows
//! its tail; a bottom-aligned list would put a short output at the bottom of the view. Lines not yet drawn count as one
//! row, or scrolling up from the end would land on the first line.
//! `text` is what the copy button copies: selection does not reach over lines, as in the container log.
//! shortcut: a line longer than PIECE bytes is cut into several items and breaks there even where it would not wrap;
//! lay out such a line as one item if jobs start printing them for reading.
use super::*;
use gpui_kit::{Div, FollowMode, ListAlignment, ListState};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

const PIECE: usize = 4096;
const LINE: f32 = 18.;

#[derive(Debug, Default, PartialEq)]
pub struct OutputChange {
    pub reset: bool,
    pub dropped: usize,
    pub truncated: bool,
    pub added: String,
}
struct Piece {
    text: SharedString,
    ends_line: bool,
}
pub struct LiveOutput {
    list: ListState,
    pieces: Rc<RefCell<VecDeque<Piece>>>,
    truncated: bool,
    #[cfg(test)]
    touched: usize,
}
impl Default for LiveOutput {
    fn default() -> Self {
        Self::new()
    }
}
impl LiveOutput {
    pub fn new() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(200.)).with_uniform_item_height(px(LINE));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            pieces: Default::default(),
            truncated: false,
            #[cfg(test)]
            touched: 0,
        }
    }
    pub fn apply(&mut self, change: OutputChange) {
        if change.reset {
            self.pieces.borrow_mut().clear();
            self.list.reset(0);
            self.list.set_follow_mode(FollowMode::Tail);
            self.truncated = false;
        }
        let noted = change.truncated && !self.truncated;
        self.truncated |= change.truncated;
        self.drop_front(change.dropped, noted);
        self.append(&change.added);
    }
    fn drop_front(&mut self, mut bytes: usize, noted: bool) {
        let mut pieces = self.pieces.borrow_mut();
        let mut gone = 0;
        while let Some(first) = pieces.front_mut().filter(|_| bytes > 0) {
            let len = first.text.len() + usize::from(first.ends_line);
            if bytes < len {
                first.text = first.text[bytes..].to_owned().into();
                break;
            }
            bytes -= len;
            pieces.pop_front();
            gone += 1;
        }
        if gone > 0 {
            self.list.splice(0..gone, 0)
        }
        if (gone > 0 || bytes > 0 || noted) && !pieces.is_empty() {
            self.list.remeasure_items(0..1);
            #[cfg(test)]
            {
                self.touched += 1
            }
        }
    }
    fn append(&mut self, text: &str) {
        let mut pieces = self.pieces.borrow_mut();
        let old = pieces.len();
        let extended = !text.is_empty() && pieces.back().is_some_and(|p| !p.ends_line);
        for part in text.split_inclusive('\n') {
            let (mut line, ends_line) = part.strip_suffix('\n').map_or((part, false), |line| (line, true));
            if let Some(last) = pieces.back_mut().filter(|p| !p.ends_line) {
                let (head, rest) = line.split_at(line.floor_char_boundary(PIECE.saturating_sub(last.text.len())));
                last.text = format!("{}{head}", last.text).into();
                last.ends_line = ends_line && rest.is_empty();
                if rest.is_empty() {
                    continue;
                }
                line = rest
            }
            loop {
                let (head, rest) = line.split_at(line.floor_char_boundary(PIECE));
                pieces.push_back(Piece {
                    text: head.to_owned().into(),
                    ends_line: ends_line && rest.is_empty(),
                });
                if rest.is_empty() {
                    break;
                }
                line = rest
            }
        }
        if extended {
            self.list.remeasure_items(old - 1..old)
        }
        self.list.splice(old..old, pieces.len() - old);
        #[cfg(test)]
        {
            self.touched += pieces.len() - old + usize::from(extended)
        }
    }
    pub fn text(&self) -> String {
        let mut text = String::new();
        for piece in self.pieces.borrow().iter() {
            text.push_str(&piece.text);
            if piece.ends_line {
                text.push('\n')
            }
        }
        text
    }
    pub fn view(&self, id: &'static str, t: &Theme) -> Div {
        let m = &t.metrics;
        let line = px(LINE * m.scale);
        let pieces = self.pieces.clone();
        let note = self.truncated.then(|| SharedString::from(rokan_app::i18n::t("ui-cert-truncated")));
        let quiet = t.color(TextTertiary);
        let rows = gpui_kit::list(self.list.clone(), move |i, _, _| {
            let text = pieces.borrow()[i].text.clone();
            div()
                .w_full()
                .min_h(line)
                .when_some(note.clone().filter(|_| i == 0), |e, note| e.child(div().text_color(quiet).child(note)))
                .child(gpui_kit::Text::new(("line", i).into(), text))
                .into_any_element()
        });
        reveal(div(), Rc::new(self.list.clone()), ScrollAxis::Vertical)
            .debug_selector(move || id.into())
            .size_full()
            .p(px(m.spacing[2]))
            .whitespace_normal()
            .font_family(t.terminal_family.clone())
            .text_size(px(m.caption))
            .line_height(line)
            .text_color(t.color(TextSecondary))
            .child(rows.size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use gpui_kit::ListOffset;

    struct Output(LiveOutput, Entity<Fixture>);
    impl Render for Output {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.)).h(px(200.)).child(self.0.view("output", &self.1.read(cx).theme))
        }
    }
    fn output(cx: &mut TestAppContext) -> (Entity<Output>, &mut VisualTestContext) {
        let (f, cx) = fixture(cx, 100, |_, _| div());
        cx.add_window_view(|_, _| Output(LiveOutput::new(), f))
    }
    fn apply(v: &Entity<Output>, change: OutputChange, cx: &mut VisualTestContext) {
        v.update(cx, |v, cx| {
            v.0.apply(change);
            cx.notify()
        });
        draw(cx)
    }
    fn added(text: impl Into<String>) -> OutputChange {
        OutputChange {
            added: text.into(),
            ..Default::default()
        }
    }

    #[gpui_kit::test]
    fn live_output_appends_only_new_text(cx: &mut TestAppContext) {
        let (v, cx) = output(cx);
        let count = |cx: &mut VisualTestContext| v.read_with(cx, |v, _| (v.0.touched, v.0.list.item_count()));
        let text = |cx: &mut VisualTestContext| v.read_with(cx, |v, _| v.0.text());
        let mut all = String::new();
        for i in 0..1000 {
            let line = format!("line {i}\n");
            all.push_str(&line);
            v.update(cx, |v, _| v.0.apply(added(line)))
        }
        assert_eq!((count(cx), text(cx) == all), ((1000, 1000), true));
        for part in ["Get:1 ", "archive", "\n\nnext"] {
            all.push_str(part);
            apply(&v, added(part), cx);
        }
        assert_eq!((count(cx), text(cx) == all), ((1005, 1003), true));
        apply(
            &v,
            OutputChange {
                dropped: 10,
                truncated: true,
                ..added(" line\n")
            },
            cx,
        );
        all = format!("{} line\n", &all[10..]);
        assert!(all.starts_with("e 1\n"));
        assert_eq!((count(cx), text(cx) == all), ((1007, 1002), true));

        let long = "é".repeat(5000);
        apply(&v, added(long.clone()), cx);
        assert_eq!(count(cx), (1010, 1005));
        assert_eq!(text(cx), all + &long);

        apply(&v, OutputChange { reset: true, ..added("new") }, cx);
        assert_eq!((count(cx), text(cx).as_str()), ((1011, 1), "new"));
        apply(
            &v,
            OutputChange {
                dropped: 3,
                ..added("after a gap")
            },
            cx,
        );
        assert_eq!((count(cx), text(cx).as_str()), ((1012, 1), "after a gap"));
        crate::shell::tests::assert_static(cx);
    }

    #[gpui_kit::test]
    fn live_output_stays_when_scrolled_up(cx: &mut TestAppContext) {
        let (v, cx) = output(cx);
        let list = v.read_with(cx, |v, _| v.0.list.clone());
        apply(&v, added("short\n"), cx);
        let area = list.viewport_bounds();
        assert!(
            list.bounds_for_item(0).unwrap().top() < area.top() + px(20.),
            "a short output starts at the top"
        );
        let lines = |from: usize, to: usize| (from..to).map(|i| format!("{i:04}\n")).collect::<String>();
        apply(&v, added(lines(0, 200)), cx);
        let last = |cx: &mut VisualTestContext| {
            draw(cx);
            list.bounds_for_item(list.item_count() - 1).is_some_and(|b| b.bottom() <= area.bottom())
        };
        assert!(last(cx), "follows the end");
        crate::bridge::scroll(cx, area.center(), 0., 400.);
        draw(cx);
        let at = list.logical_scroll_top();
        assert!(!last(cx) && at.item_ix > 100, "{at:?}");
        apply(&v, added(lines(200, 300)), cx);
        apply(
            &v,
            OutputChange {
                dropped: 6 + 5 * 9,
                truncated: true,
                ..added("tail")
            },
            cx,
        );
        let ListOffset { item_ix, offset_in_item } = list.logical_scroll_top();
        assert_eq!((item_ix, offset_in_item), (at.item_ix - 10, at.offset_in_item));
        assert!(!last(cx));
        crate::bridge::scroll(cx, area.center(), 0., -9000.);
        assert!(last(cx));
        apply(&v, added(" of it\nlast"), cx);
        assert!(last(cx), "follows again once the end is reached");
        crate::bridge::scroll(cx, area.center(), 0., 400.);
        assert!(!last(cx));
        apply(
            &v,
            OutputChange {
                reset: true,
                ..added(lines(0, 100))
            },
            cx,
        );
        assert!(last(cx), "another run starts at its end");
        crate::shell::tests::assert_static(cx);
    }
}
