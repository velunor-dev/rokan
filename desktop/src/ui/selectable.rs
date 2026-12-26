//! How a selectable row looks and reads, in one place: the selected fill (SelectionRow for table and list rows,
//! SelectionNav raised as `raised(.., selected)` for sidebar and navigation rows), HoverRow fading in on rows that are not selected and HoverButton while
//! one is pressed, aria-selected, and Role::Row for table and list rows; navigation rows keep their button role.
//! `selectable` does all of it on the element that spans the row and carries its id. A row whose container paints
//! (`panel_table_row`, through `fill`) marks the control that stands for it with `row_semantics`.
//! `hover_fill` is the one way to give a surface a hover fill: it adds `motion::Feedback` as a child, so call it before
//! adding the content and after setting the corner radius; a disabled button gets none. desktop/scripts/check.sh keeps
//! pages from setting a hover background of their own.
//! shortcut: a plain `Div` has no id to key the fade by, so it keeps an instant hover fill; `panel_table_row` rows get
//! the fade once the table rows carry ids.
use super::*;
use gpui_kit::{Div, Hsla, Role, Stateful};

#[derive(Clone, Copy, PartialEq)]
pub enum RowKind {
    Table,
    Nav,
}

pub trait Fillable: Styled + ParentElement + FluentBuilder + Sized {
    fn inert(&self) -> bool {
        false
    }
    fn light(self, feedback: motion::Feedback) -> Self {
        self.child(feedback)
    }
}
impl Fillable for Div {
    fn light(self, feedback: motion::Feedback) -> Self {
        let fill = feedback.fill;
        self.hover(move |s| s.bg(fill))
    }
}
impl Fillable for Stateful<Div> {}
impl Fillable for base::Button {
    fn inert(&self) -> bool {
        self.is_disabled()
    }
}
impl Fillable for base::Tab {}
impl Fillable for base::Radio {}

pub trait SelectableRow: Fillable + StatefulInteractiveElement {
    fn row_role(self) -> Self;
}
impl SelectableRow for Stateful<Div> {
    fn row_role(self) -> Self {
        self.role(Role::Row)
    }
}
impl SelectableRow for base::Button {
    fn row_role(self) -> Self {
        self.role(Role::Row)
    }
}

pub fn selectable<E: SelectableRow>(row: E, selected: bool, kind: RowKind, t: &Theme) -> E {
    fill(row_semantics(row, selected, kind), selected, kind, t)
}

pub fn row_semantics<E: SelectableRow>(row: E, selected: bool, kind: RowKind) -> E {
    row.when(kind == RowKind::Table, SelectableRow::row_role).aria_selected(selected)
}

pub fn fill<E: Fillable>(row: E, selected: bool, kind: RowKind, t: &Theme) -> E {
    match (selected, kind) {
        (true, RowKind::Table) => return row.bg(t.color(SelectionRow)),
        (true, RowKind::Nav) => return raised(row.bg(t.color(SelectionNav)), t, false, true),
        _ => {}
    }
    hover_fill(row, t.color(HoverRow), Some(t.color(HoverButton)), t)
}

pub fn hover_fill<E: Fillable>(mut row: E, fill: Hsla, press: Option<Hsla>, t: &Theme) -> E {
    if row.inert() {
        return row;
    }
    let radius = row.style().corner_radii.top_left.unwrap_or_default();
    let feedback = motion::Feedback::new(fill, radius, t.motion);
    row.light(match press {
        Some(press) => feedback.press(press),
        None => feedback,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[gpui_kit::test]
    fn selectable_rows_fill_hover_and_report_selection(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let row = |i: usize| control(("row", i), format!("Row {i}"), t).w(px(200.)).h(px(32.));
            div()
                .child(selectable(row(0), true, RowKind::Table, t))
                .child(selectable(row(1), false, RowKind::Table, t))
                .child(selectable(div().id("div-row").w(px(200.)).h(px(32.)), true, RowKind::Table, t))
                .child(selectable(control("nav", "Nav", t).w(px(200.)).h(px(32.)), true, RowKind::Nav, t))
        });
        cx.update(|w, _| {
            for (id, selected, role) in [
                (ElementId::from(("row", 0usize)), true, Role::Row),
                (("row", 1usize).into(), false, Role::Row),
                ("nav".into(), true, Role::Button),
            ] {
                let row = w.find(id.clone());
                assert_eq!((row.selected(), row.role()), (Some(selected), Some(role)), "{id:?}");
            }
        });
        assert_eq!((fills(&s, SelectionRow, cx), fills(&s, SelectionNav, cx), fills(&s, HoverRow, cx)), (2, 1, 0));
        cx.update(|w, _| {
            let nav = w.find("nav").bounds().scale(w.scale_factor());
            let shadows = &w.painted_scene().shadows;
            assert!(
                !shadows.is_empty() && shadows.iter().all(|s| nav.contains(&s.bounds.center())),
                "only the selected nav row is raised"
            );
        });
        for (i, hover_fills) in [(0usize, (2, 0)), (1, (2, 1))] {
            let center = cx.update(|w, _| w.find(("row", i)).bounds().center());
            cx.simulate_mouse_move(center, None, Default::default());
            frame(cx, std::time::Duration::from_secs(1));
            assert_eq!((fills(&s, SelectionRow, cx), fills(&s, HoverRow, cx)), hover_fills, "row {i}");
        }
    }

    fn row(s: &Fixture, _: &mut Context<Fixture>) -> Div {
        let t = &s.theme;
        div().p(px(8.)).child(
            selectable(
                control("row", "Row", t).disabled(s.events.contains(&1)).w(px(200.)).h(px(32.)),
                false,
                RowKind::Table,
                t,
            )
            .child(control("inner", "Inner", t).size(px(16.))),
        )
    }
    fn lit(s: &Entity<Fixture>, cx: &mut VisualTestContext) -> Option<f32> {
        cx.update(|w, cx| {
            let hover = s.read(cx).theme.color(HoverRow);
            let quads = &w.painted_scene().quads;
            let same = |c: gpui_kit::Hsla| (c.h, c.s, c.l) == (hover.h, hover.s, hover.l);
            quads.iter().filter_map(|q| q.background.as_solid()).find(|c| same(*c)).map(|c| c.a / hover.a)
        })
    }
    fn hover(cx: &mut VisualTestContext, id: &'static str) {
        let at = cx.update(|w, _| w.find(id).bounds().center());
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
    }

    #[gpui_kit::test]
    fn row_hover_fades_in_and_out_over_the_hover_time(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, row);
        let instant = s.read_with(cx, |s, _| s.theme.motion.instant);
        let half = std::time::Duration::from_secs_f64(instant / 2.);
        hover(cx, "row");
        frame(cx, half);
        assert!(lit(&s, cx).is_some_and(|a| a > 0. && a < 1.), "{:?}", lit(&s, cx));
        frame(cx, half * 3);
        assert_eq!(lit(&s, cx), Some(1.));
        hover(cx, "inner");
        frame(cx, half * 3);
        assert_eq!(lit(&s, cx), Some(1.), "stays lit over a control inside the row");
        cx.simulate_mouse_move(point(px(400.), px(400.)), None, Default::default());
        draw(cx);
        frame(cx, half);
        assert!(lit(&s, cx).is_some_and(|a| a > 0. && a < 1.), "{:?}", lit(&s, cx));
        frame(cx, half * 3);
        assert_eq!(lit(&s, cx), None);
    }

    #[gpui_kit::test]
    fn row_hover_lights_at_once_without_motion_and_never_when_disabled(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, row);
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        hover(cx, "row");
        draw(cx);
        assert_eq!(lit(&s, cx), Some(1.));
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Allow, cx));
        cx.simulate_mouse_move(point(px(400.), px(400.)), None, Default::default());
        frame(cx, std::time::Duration::from_secs(1));
        cx.deactivate_window();
        hover(cx, "row");
        draw(cx);
        assert_eq!(lit(&s, cx), Some(1.));
        cx.update(|w, _| w.activate_window());
        s.update(cx, |s, cx| {
            s.events.push(1);
            cx.notify()
        });
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!(lit(&s, cx), None);
    }

    #[gpui_kit::test]
    fn pressing_a_row_fills_it_with_the_press_colour(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, row);
        hover(cx, "row");
        let at = cx.update(|w, _| w.find("row").bounds().center());
        cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!((fills(&s, HoverButton, cx), lit(&s, cx)), (1, None));
        cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!((fills(&s, HoverButton, cx), lit(&s, cx)), (0, Some(1.)));
    }

    #[gpui_kit::test]
    fn a_press_released_between_draws_or_outside_does_not_stick(cx: &mut TestAppContext) {
        use gpui_kit::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
        let (s, cx) = fixture(cx, 100, row);
        hover(cx, "row");
        let at = cx.update(|w, _| w.find("row").bounds().center());
        let away = point(px(400.), px(400.));
        let down = |position| {
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            })
        };
        let moved = |position, pressed_button| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button,
                ..Default::default()
            })
        };
        cx.update(|w, cx| {
            w.dispatch_event(down(at), cx);
            w.dispatch_event(moved(away, Some(MouseButton::Left)), cx);
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: away,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        });
        hover(cx, "row");
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!((fills(&s, HoverButton, cx), lit(&s, cx)), (0, Some(1.)), "released between draws");
        cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!(fills(&s, HoverButton, cx), 1);
        cx.update(|w, cx| w.dispatch_event(moved(at, None), cx));
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!((fills(&s, HoverButton, cx), lit(&s, cx)), (0, Some(1.)), "released outside the window");
    }
}
