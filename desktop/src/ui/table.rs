//! Row roots must be keyed by record identity so repeated actions keep their state across sorts.
use super::*;
use gpui_kit::{Axis, Div, Stateful};
use std::rc::Rc;

pub(crate) fn row_rule<E: Styled>(row: E, theme: &Theme) -> E {
    row.font_features(numeric())
        .border_b(px(theme.metrics.separator))
        .border_color(theme.color(Hairline))
}

pub struct Column {
    pub title: SharedString,
    pub width: f32,
    pub min_width: f32,
    pub sortable: bool,
    pub help: Option<SharedString>,
}
impl Column {
    pub fn new(title: impl Into<SharedString>, width: f32) -> Self {
        Self {
            title: title.into(),
            width,
            min_width: width,
            sortable: true,
            help: None,
        }
    }
    pub fn help(mut self, help: Option<impl Into<SharedString>>) -> Self {
        self.help = help.map(Into::into);
        self
    }
    pub fn min_width(mut self, min: f32) -> Self {
        self.min_width = min;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub descending: bool,
}

pub struct Table<F> {
    columns: Vec<Column>,
    rows: usize,
    render_row: F,
    sort: Option<Sort>,
    on_empty_click: Option<Listener<gpui_kit::ClickEvent>>,
    on_sort: Option<Listener<Sort>>,
    on_resize: Option<Listener<(usize, f32)>>,
    menu: Option<Menu>,
}
pub fn table<F: Fn(usize, &[Column], &mut Window, &mut App) -> Stateful<Div> + 'static>(columns: Vec<Column>, rows: usize, render_row: F) -> Table<F> {
    Table {
        columns,
        rows,
        render_row,
        sort: None,
        on_empty_click: None,
        on_sort: None,
        on_resize: None,
        menu: None,
    }
}
impl<F: Fn(usize, &[Column], &mut Window, &mut App) -> Stateful<Div> + 'static> Table<F> {
    pub fn sort(mut self, current: Option<Sort>, f: impl Fn(&Sort, &mut Window, &mut App) + 'static) -> Self {
        self.sort = current;
        self.on_sort = Some(Rc::new(f));
        self
    }
    pub fn on_empty_click(mut self, f: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_empty_click = Some(Rc::new(f));
        self
    }
    pub fn on_resize(mut self, f: impl Fn(&(usize, f32), &mut Window, &mut App) + 'static) -> Self {
        self.on_resize = Some(Rc::new(f));
        self
    }
    pub fn header_menu(mut self, menu: Menu) -> Self {
        self.menu = Some(menu);
        self
    }
    pub fn build(self, id: &'static str, t: &Theme) -> impl IntoElement {
        self.build_with_height(id, t.metrics.h32, t)
    }
    pub(crate) fn build_with_height(mut self, id: &'static str, height: f32, t: &Theme) -> impl IntoElement {
        let m = &t.metrics;
        let mut header = div()
            .flex()
            .flex_none()
            .h(px(m.h28))
            .border_b(px(m.separator))
            .border_color(t.color(Separator))
            .text_size(px(m.caption))
            .text_color(t.color(TextTertiary));
        for (i, column) in self.columns.iter_mut().enumerate() {
            let sort = self.sort.filter(|sort| sort.column == i);
            column.width = column.width.max(column.min_width) * m.scale;
            column.min_width *= m.scale;
            let width = column.width;
            let heading = control(("heading", i), column.title.clone(), t)
                .disabled(!column.sortable || self.on_sort.is_none())
                .w_full()
                .h_full()
                .px(px(m.spacing[1]))
                .gap(px(m.spacing[0]))
                .justify_start()
                .when(sort.is_some(), |e| e.font_weight(SEMIBOLD).text_color(t.color(Text)))
                .child(div().min_w_0().truncate().child(column.title.clone()))
                .when_some(sort, |e, s| {
                    e.child(icon(
                        if s.descending { Glyph::CaretDown } else { Glyph::CaretUp },
                        px(m.caption * 0.8),
                        t.color(Text),
                    ))
                })
                .when_some(self.on_sort.clone(), |e, f| {
                    e.on_click(move |_, w, cx| {
                        f(
                            &Sort {
                                column: i,
                                descending: sort.is_some_and(|s| !s.descending),
                            },
                            w,
                            cx,
                        )
                    })
                });
            let heading = match column.help.clone() {
                Some(help) => tooltip(("heading-tip", i), help, heading, t).size_full().into_any_element(),
                None => heading.into_any_element(),
            };
            let scale = m.scale;
            let cell = div()
                .relative()
                .flex_none()
                .w(px(width))
                .child(heading)
                .when_some(self.on_resize.clone(), |e, f| {
                    e.child(
                        splitter(column.title.clone(), Axis::Horizontal, width, 1., t)
                            .limits(column.min_width..=f32::MAX)
                            .step(m.spacing[1])
                            .on_change(move |width, w, cx| f(&(i, width / scale), w, cx))
                            .build()
                            .absolute()
                            .top_0()
                            .right_0()
                            .h_full(),
                    )
                });
            header = header.child(cell);
        }
        let list = uniform_list("rows", self.rows, move |range, w, cx| {
            range
                .map(|index| (self.render_row)(index, &self.columns, w, cx).font_features(numeric()).h(px(height)))
                .collect()
        })
        .flex_1()
        .min_h_0();
        let header = match self.menu {
            Some(menu) => menu.over("columns", header, t).into_any_element(),
            None => header.into_any_element(),
        };
        let body = div().id(id).size_full().flex().flex_col().child(header);
        if let Some(click) = self.on_empty_click {
            body.child(
                div()
                    .id("table-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .on_click(move |event, w, cx| click(event, w, cx))
                    .child(list),
            )
        } else {
            body.child(list)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    #[allow(clippy::disallowed_methods)]
    fn row_actions_follow_record_after_sort(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |s, cx| {
            let owner = cx.entity();
            let reversed = !s.events.is_empty();
            let table = table(vec![Column::new("Host", 160.)], 20, move |i, _, _, _| {
                let id = if reversed { i ^ 1 } else { i };
                let owner = owner.clone();
                div().id(("record", id)).child(
                    base::Button::new("Connect")
                        .accessibility_label(format!("Host {id}"))
                        .hover(|s| s.bg(gpui_kit::rgb(0x123456)))
                        .child("Connect")
                        .on_click(move |_, _, cx| owner.update(cx, |s, _| s.events.push(id))),
                )
            })
            .build("grid", &s.theme);
            div().child(div().w(px(400.)).h(px(200.)).child(table))
        });
        key(cx, "tab");
        view.update(cx, |s, cx| {
            s.events.push(9);
            cx.notify()
        });
        draw(cx);
        cx.update(|w, _| {
            assert_eq!(w.find_by_label("Host 0").focused(), Some(true));
            assert_eq!(w.find_by_label("Host 1").focused(), Some(false));
        });
        let position = cx.update(|w, _| w.find_by_label("Host 0").bounds().center());
        cx.simulate_mouse_move(position, None, Default::default());
        draw(cx);
        cx.update(|w, _| {
            let mut hovered = w
                .painted_scene()
                .quads
                .iter()
                .filter(|q| q.background.as_solid() == Some(gpui_kit::rgb(0x123456).into()));
            assert!(hovered.next().unwrap().bounds.contains(&position.scale(w.scale_factor())));
            assert!(hovered.next().is_none());
        });
        crate::bridge::scroll(cx, position, 0., -32.);
        cx.update(|w, _| {
            let record = w.find_by_label("Host 0");
            assert!(record.bounds().center().y < position.y);
            assert_eq!(record.focused(), Some(true));
        });
        key(cx, "enter");
        view.read_with(cx, |s, _| assert_eq!(s.events, [9, 0]));
    }

    #[gpui_kit::test]
    #[allow(clippy::disallowed_methods)]
    fn tab_scrolls_a_half_visible_row_fully_in(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let grid = table(vec![Column::new("Host", 160.)], 20, |i, _, _, _| {
                div()
                    .id(("record", i))
                    .child(base::Button::new("Connect").accessibility_label(format!("Host {i}")).child("Connect"))
            })
            .build("grid", &s.theme);
            div().child(div().w(px(400.)).h(px(200.)).child(grid))
        });
        let host = |i: usize, cx: &mut VisualTestContext| cx.update(|w, _| w.find_by_label(&format!("Host {i}")));
        let half = (0..20).find(|&i| host(i, cx).bounds().bottom() > px(200.)).unwrap();
        assert!(host(half, cx).bounds().top() < px(200.));
        for _ in 0..=half {
            key(cx, "tab");
        }
        let row = host(half, cx);
        assert_eq!(row.focused(), Some(true));
        assert!(row.bounds().bottom() <= px(200.), "{:?}", row.bounds());
    }

    #[gpui_kit::test]
    fn table_sorts_and_virtualizes(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let count = s.rendered.clone();
            let sorted = s.events.last().map(|descending| Sort {
                column: 0,
                descending: *descending == 1,
            });
            let grid = table(vec![Column::new("Address", 160.)], 5000, move |index, _, _, _| {
                count.set(count.get() + 1);
                div().id(("record", index)).child(index.to_string())
            })
            .sort(
                sorted,
                cx.listener(|s, sort: &Sort, _, cx| {
                    assert_eq!(sort.column, 0);
                    s.events.push(sort.descending as usize);
                    cx.notify()
                }),
            )
            .build("hosts", &s.theme);
            div().child(div().w(px(400.)).h(px(200.)).child(grid))
        });
        s.read_with(cx, |s, _| assert!((1..30).contains(&s.rendered.get()), "{}", s.rendered.get()));
        for _ in 0..2 {
            click(cx, ("heading", 0usize));
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [0, 1]));
        cx.update(|w, _| assert_eq!(w.find(("heading", 0usize)).bounds().size.width, px(160.)));
    }
}
