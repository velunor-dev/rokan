//! `sliding_row` is the selection of RokanViews/Sidebar/SidebarTable.swift for adjacent rows h32 tall; `geometry`
//! fits it to other row lists, such as the manage sections in ManagePage.swift, whose rows sit a gap apart. Rows with
//! the same id share one track, so nothing that scopes element ids, such as ui::tooltip, may wrap a row; a row's help
//! goes on its button through `with_help`.
//! At rest the selected row paints its own raised fill and only it and the first row read the track. While the block
//! moves, the selected row hides its fill and relief and the first rendered row (`first`, for virtual lists) carries the block, so it
//! paints under every row it crosses, starting off screen when the old row is.
//! A change from or to nothing selected does not slide, so moving in from outside the list appears without sliding.
use super::*;
use gpui_kit::Hsla;
use rokan_app::theme::MotionTokens;

pub fn sidebar_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    leading: impl IntoElement,
    count: Option<SharedString>,
    selected: bool,
    t: &Theme,
) -> base::Button {
    row(id, title, Some(leading.into_any_element()), count, selected, t)
}

pub fn sidebar_text_row(id: impl Into<ElementId>, title: impl Into<SharedString>, count: Option<SharedString>, selected: bool, t: &Theme) -> base::Button {
    row(id, title, None, count, selected, t)
}

fn row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    leading: Option<gpui_kit::AnyElement>,
    count: Option<SharedString>,
    selected: bool,
    t: &Theme,
) -> base::Button {
    let m = &t.metrics;
    let title = title.into();
    let row = control(id, title.clone(), t)
        .selected(selected)
        .w_full()
        .h(px(m.h32))
        .text_size(px(m.body))
        .px(px(m.spacing[2]))
        .gap(px(m.spacing[1]))
        .rounded(px(m.radius_panel));
    selectable(row, selected, RowKind::Nav, t)
        .children(leading.map(|leading| div().size(px(m.icon_small)).flex_none().flex().items_center().justify_center().child(leading)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.color(if selected { TextEmphasis } else { Text }))
                .when(selected, |e| e.font_weight(MEDIUM))
                .child(title),
        )
        .when_some(count, |e, count| {
            e.child(
                div()
                    .font_features(numeric())
                    .text_size(px(m.caption))
                    .text_color(t.color(TextSecondary))
                    .child(count),
            )
        })
}

#[derive(IntoElement)]
pub struct SlidingRow {
    id: ElementId,
    index: usize,
    selected: Option<usize>,
    first: usize,
    row: base::Button,
    fill: Hsla,
    height: f32,
    pitch: f32,
    radius: f32,
    relief: Vec<gpui_kit::BoxShadow>,
    motion: MotionTokens,
}
pub fn sliding_row(id: impl Into<ElementId>, index: usize, selected: Option<usize>, row: base::Button, t: &Theme) -> SlidingRow {
    let m = &t.metrics;
    SlidingRow {
        id: id.into(),
        index,
        selected,
        first: 0,
        row,
        fill: t.color(SelectionNav),
        height: m.h32,
        pitch: m.h32,
        radius: m.radius_panel,
        relief: relief(t, false, true),
        motion: t.motion,
    }
}
impl SlidingRow {
    pub fn first(mut self, first: usize) -> Self {
        self.first = first;
        self
    }
    pub fn geometry(mut self, height: f32, gap: f32, radius: f32) -> Self {
        self.height = height;
        self.pitch = height + gap;
        self.radius = radius;
        self
    }
}
impl RenderOnce for SlidingRow {
    #[allow(clippy::disallowed_methods)]
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            index,
            selected,
            first,
            row,
            fill,
            height,
            pitch,
            radius,
            relief,
            motion,
        } = self;
        let target = selected == Some(index);
        if index != first && !target {
            return row.into_any_element();
        }
        let layout = u64::from(pitch.to_bits()) << 32 | u64::from(height.to_bits());
        let span = |_: &Window| [selected.unwrap_or(index) as f32 * pitch, height];
        let Some([top, height]) = super::motion::selection(&id, selected, layout, motion, w, cx, span) else {
            return row.into_any_element();
        };
        let row = if target { row.bg(gpui_kit::transparent_black()).shadow(vec![]) } else { row };
        if index != first {
            return row.into_any_element();
        }
        div()
            .relative()
            .w_full()
            .child(
                div()
                    .debug_selector(|| "selection-slide".into())
                    .absolute()
                    .left_0()
                    .w_full()
                    .top(px(top - first as f32 * pitch))
                    .h(px(height))
                    .rounded(px(radius))
                    .bg(fill)
                    .shadow(relief),
            )
            .child(row)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use std::time::Duration;

    #[gpui_kit::test]
    fn sliding_rows_move_one_block_under_the_list(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let selected = s.events.last().copied().filter(|i| *i < 3);
            div().w(px(200.)).flex().flex_col().children((0..3).map(|i| {
                let row = sidebar_row(("row", i), format!("Row {i}"), div(), None, selected == Some(i), &s.theme).on_click(cx.listener(move |s, _, _, cx| {
                    s.events.push(i);
                    cx.notify()
                }));
                sliding_row("rows", i, selected, row, &s.theme)
            }))
        });
        let fills = |cx: &mut VisualTestContext| fills(&s, SelectionNav, cx);
        let lifted = |cx: &mut VisualTestContext| {
            cx.update(|w, _| {
                let scale = w.scale_factor();
                let rows: Vec<_> = w
                    .painted_scene()
                    .shadows
                    .iter()
                    .filter(|s| !s.inset.as_bool())
                    .map(|s| s.bounds.center())
                    .collect();
                (0..3usize)
                    .filter(|i| rows.iter().any(|c| w.find(("row", *i)).bounds().scale(scale).contains(c)))
                    .collect::<Vec<_>>()
            })
        };
        let row = |i: usize, cx: &mut VisualTestContext| cx.update(|w, _| w.find(("row", i)).bounds());
        let settle = |cx: &mut VisualTestContext| {
            frame(cx, Duration::from_secs(2));
            assert!(cx.debug_bounds("selection-slide").is_none());
        };
        assert_eq!(fills(cx), 0);
        click(cx, ("row", 1usize));
        assert!(cx.debug_bounds("selection-slide").is_none());
        assert_eq!(fills(cx), 1);
        assert_eq!(lifted(cx), [1]);
        let (middle, last) = (row(1, cx), row(2, cx));
        click(cx, ("row", 2usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(middle));
        assert_eq!(fills(cx), 1);
        frame(cx, Duration::from_millis(80));
        let block = cx.debug_bounds("selection-slide").unwrap();
        assert!(block.top() > middle.top() && block.top() < last.top(), "{block:?}");
        let shadows = cx.update(|w, _| w.painted_scene().shadows.iter().filter(|s| !s.inset.as_bool()).count());
        assert_eq!(shadows, 1);
        settle(cx);
        assert_eq!(fills(cx), 1);
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        click(cx, ("row", 0usize));
        assert!(cx.debug_bounds("selection-slide").is_none());
        assert_eq!(fills(cx), 1);
    }

    #[gpui_kit::test]
    fn sliding_rows_draw_from_the_first_rendered_row(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let selected = s.events.last().copied().or(Some(0));
            div().w(px(200.)).mt(px(64.)).flex().flex_col().children((1..3).map(|i| {
                let row = sidebar_row(("row", i), format!("Row {i}"), div(), None, selected == Some(i), &s.theme).on_click(cx.listener(move |s, _, _, cx| {
                    s.events.push(i);
                    cx.notify()
                }));
                sliding_row("rows", i, selected, row, &s.theme).first(1)
            }))
        });
        let row = |i: usize, cx: &mut VisualTestContext| cx.update(|w, _| w.find(("row", i)).bounds());
        let (middle, last) = (row(1, cx), row(2, cx));
        assert_eq!(fills(&s, SelectionNav, cx), 0);
        click(cx, ("row", 2usize));
        let above = gpui_kit::Bounds::new(point(middle.left(), middle.top() - (last.top() - middle.top())), middle.size);
        assert_eq!(cx.debug_bounds("selection-slide"), Some(above));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        frame(cx, Duration::from_millis(80));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        frame(cx, Duration::from_secs(2));
        assert!(cx.debug_bounds("selection-slide").is_none());
        click(cx, ("row", 1usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(last));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
    }

    #[gpui_kit::test]
    fn sliding_rows_step_over_the_row_gap(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let (t, selected) = (&s.theme, s.events.last().copied());
            let m = &t.metrics;
            let rows = div().flex().flex_col().gap(px(2.)).children((0..3).map(|i| {
                let row = control(("tight", i), format!("Row {i}"), t)
                    .w(px(36.))
                    .h(px(m.h28))
                    .rounded(px(m.radius))
                    .when(selected == Some(i), |b| b.bg(t.color(SelectionNav)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.events.push(i);
                        cx.notify()
                    }));
                sliding_row("tight", i, selected, row, t).geometry(m.h28, 2., m.radius)
            }));
            div().w(px(200.)).flex().flex_col().items_center().child(rows)
        });
        let row = |i: usize, cx: &mut VisualTestContext| cx.update(|w, _| w.find(("tight", i)).bounds());
        click(cx, ("tight", 2usize));
        let (first, last) = (row(0, cx), row(2, cx));
        click(cx, ("tight", 0usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(last));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        frame(cx, Duration::from_millis(80));
        let block = cx.debug_bounds("selection-slide").unwrap();
        assert!(block.top() > first.top() && block.top() < last.top(), "{block:?}");
        assert_eq!((block.left(), block.size), (first.left(), first.size));
        frame(cx, Duration::from_secs(2));
        assert!(cx.debug_bounds("selection-slide").is_none());
        assert_eq!(fills(&s, SelectionNav, cx), 1);
        cx.simulate_mouse_move(point(px(190.), px(190.)), None, Default::default());
        click(cx, ("tight", 1usize));
        assert_eq!(cx.debug_bounds("selection-slide"), Some(first));
        assert_eq!(fills(&s, SelectionNav, cx), 1);
    }
}
