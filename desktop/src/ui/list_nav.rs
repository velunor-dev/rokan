//! Up and Down on a single-selection list. Pages call `arrows(current, len)` from their key handler and only select the
//! position it returns. Positions count the rows that can be selected, in display order: a list with headers or
//! collapsed groups passes just those rows and maps a position back through its `reveal`.
//! `key` takes plain Up and Down and consumes them even at either end, so the focused input or scroll area behind the
//! list never acts on them. With nothing selected Down picks the first row and Up the last; at either end the list
//! stays put unless it wraps, and a multi-selection (`many`) collapses to its current row there. Reveal scrolls the row
//! just into view.
//! Keyboard focus follows the selection (roving focus). A `ListFocus` holds two handles: the selected row carries `row`
//! through `rove` (other rows take no focus, so Tab enters the list once and Menu or Shift+F10 reach the selected row),
//! and the list container always tracks `list`, which is a Tab stop only while no row carries focus. A press on a row
//! that takes no focus, and `focus` on `arrows`, move focus to `row`. Each time the container renders, `Roving` defers
//! a check that moves focus held by either handle to `row` when the selected row is mounted and to `list` when it is
//! not (scrolled out of a virtual list, filtered away, folding away, or the list is empty), so arrows keep reaching the list and
//! Menu reaches the row once it is back. What the check finds is kept, and a change draws the view again, so Tab enters
//! the list also while its selected row is not mounted. `Roving` wraps the container instead of adding a child, so the children that
//! ScrollHandle reveal counts stay the rows.
//! Pages keep the container rendered while the list is empty, and run their own action keys only while `owns` holds,
//! never for a control inside a row.
//! desktop/scripts/check.sh ratchets the hand-written arrow arms left outside ui/ and terminal/.
use super::*;
use gpui_kit::{Axis, FocusHandle, KeyDownEvent, MouseButton, Role, ScrollHandle, ScrollStrategy, UniformListScrollHandle, base::VirtualListScrollHandle};

pub fn step(down: bool, current: Option<usize>, len: usize, wrap: bool) -> Option<usize> {
    let last = len.checked_sub(1)?;
    match (current.filter(|i| *i <= last), down) {
        (None, true) => Some(0),
        (None, false) => Some(last),
        (Some(i), true) if i < last => Some(i + 1),
        (Some(i), false) if i > 0 => Some(i - 1),
        (Some(_), down) => wrap.then_some(if down { 0 } else { last }),
    }
}

pub trait Reveal {
    fn reveal(&self, row: usize);
}
impl Reveal for UniformListScrollHandle {
    fn reveal(&self, row: usize) {
        self.scroll_to_item(row, ScrollStrategy::Nearest)
    }
}
impl Reveal for VirtualListScrollHandle {
    fn reveal(&self, row: usize) {
        self.scroll_to_item(row, ScrollStrategy::Nearest)
    }
}
impl Reveal for ScrollHandle {
    fn reveal(&self, row: usize) {
        self.scroll_to_item(row)
    }
}
impl<F: Fn(usize)> Reveal for F {
    fn reveal(&self, row: usize) {
        self(row)
    }
}

pub fn heading(e: &KeyDownEvent) -> Option<(Axis, bool)> {
    let heading = match e.keystroke.key.as_str() {
        "down" => (Axis::Vertical, true),
        "up" => (Axis::Vertical, false),
        "right" => (Axis::Horizontal, true),
        "left" => (Axis::Horizontal, false),
        _ => return None,
    };
    let m = e.keystroke.modifiers;
    (!(m.control || m.alt || m.shift || m.platform)).then_some(heading)
}

pub struct Arrows<'a> {
    current: Option<usize>,
    len: usize,
    wrap: bool,
    many: bool,
    reveal: Option<&'a dyn Reveal>,
    focus: Option<&'a FocusHandle>,
}
pub fn arrows<'a>(current: Option<usize>, len: usize) -> Arrows<'a> {
    Arrows {
        current,
        len,
        wrap: false,
        many: false,
        reveal: None,
        focus: None,
    }
}
impl<'a> Arrows<'a> {
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }
    pub fn many(mut self, many: bool) -> Self {
        self.many = many;
        self
    }
    pub fn reveal(mut self, reveal: &'a dyn Reveal) -> Self {
        self.reveal = Some(reveal);
        self
    }
    pub fn focus(mut self, focus: &'a FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }
    pub fn key(self, e: &KeyDownEvent, w: &mut Window, cx: &mut App) -> Option<usize> {
        let Some((Axis::Vertical, down)) = heading(e) else { return None };
        cx.stop_propagation();
        let next = step(down, self.current, self.len, self.wrap)
            .filter(|n| Some(*n) != self.current)
            .or(self.current.filter(|_| self.many))?;
        if let Some(reveal) = self.reveal {
            reveal.reveal(next)
        }
        if let Some(focus) = self.focus {
            focus.focus(w, cx)
        }
        Some(next)
    }
}

pub fn rove(row: base::Button, selected: bool, focus: &ListFocus) -> base::Button {
    if selected { row.track_focus(&focus.row) } else { row.focusable(false) }
}

#[derive(Clone)]
pub struct ListFocus {
    list: FocusHandle,
    row: FocusHandle,
}
impl ListFocus {
    pub fn new(cx: &mut App) -> Self {
        Self {
            list: cx.focus_handle(),
            row: cx.focus_handle(),
        }
    }
    pub fn row(&self) -> &FocusHandle {
        &self.row
    }
    pub fn owns(&self, w: &Window) -> bool {
        self.list.is_focused(w) || self.row.is_focused(w)
    }
}

#[derive(IntoElement)]
pub struct Roving<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static> {
    list: E,
    focus: ListFocus,
    carried: bool,
}

pub fn roving<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static>(
    list: E,
    focus: &ListFocus,
    carried: bool,
    kind: RowKind,
    label: impl Into<SharedString>,
) -> Roving<E> {
    let press = focus.row.clone();
    let list = list
        .track_focus(&focus.list)
        .role(if kind == RowKind::Table { Role::Table } else { Role::List })
        .aria_label(label)
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            if !w.default_prevented() {
                press.focus(w, cx);
                w.prevent_default()
            }
        });
    Roving {
        list,
        focus: focus.clone(),
        carried,
    }
}

impl<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static> RenderOnce for Roving<E> {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let ListFocus { list, row } = self.focus;
        let mounted = w.use_keyed_state(&row, cx, |_, _| true);
        let list = list.tab_stop(!(self.carried && *mounted.read(cx)));
        let carried = self.carried;
        w.defer(cx, move |w, cx| {
            let shows = row.is_rendered(w) && !super::fold::inert(&row, w);
            if carried && *mounted.read(cx) != shows {
                mounted.update(cx, |mounted, cx| {
                    *mounted = shows;
                    cx.notify()
                })
            }
            let target = if shows { &row } else { &list };
            if (row.is_focused(w) || list.is_focused(w)) && !target.is_focused(w) {
                target.focus(w, cx)
            }
        });
        self.list
    }
}
impl<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static> Styled for Roving<E> {
    fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
        self.list.style()
    }
}
impl<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static> ParentElement for Roving<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui_kit::AnyElement>) {
        self.list.extend(elements)
    }
}
impl<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static> InteractiveElement for Roving<E> {
    fn interactivity(&mut self) -> &mut gpui_kit::Interactivity {
        self.list.interactivity()
    }
}
impl<E: StatefulInteractiveElement + ParentElement + Styled + IntoElement + 'static> StatefulInteractiveElement for Roving<E> {}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[test]
    fn steps_clamp_wrap_and_start_from_either_end() {
        for (down, current, len, wrap, next) in [
            (true, None, 3, false, Some(0)),
            (false, None, 3, false, Some(2)),
            (true, Some(0), 3, false, Some(1)),
            (false, Some(1), 3, false, Some(0)),
            (true, Some(2), 3, false, None),
            (false, Some(0), 3, false, None),
            (true, Some(2), 3, true, Some(0)),
            (false, Some(0), 3, true, Some(2)),
            (true, Some(7), 3, false, Some(0)),
            (true, None, 0, true, None),
            (false, Some(0), 1, true, Some(0)),
        ] {
            assert_eq!(step(down, current, len, wrap), next, "{down} {current:?} {len} {wrap}");
        }
    }

    #[gpui_kit::test]
    fn arrows_select_visible_rows_reveal_and_consume_the_key(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let visible = [0usize, 2, 5];
            let current = s.events.iter().rev().find(|i| **i < 100).and_then(|i| visible.iter().position(|v| v == i));
            div()
                .on_key_down(cx.listener(|s, _: &KeyDownEvent, _, _| s.events.push(100)))
                .child(control("list", "List", &s.theme).on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                    let revealed = std::cell::Cell::new(None);
                    if let Some(p) = arrows(current, visible.len()).reveal(&|p| revealed.set(Some(visible[p]))).key(e, w, cx) {
                        assert_eq!(revealed.get(), Some(visible[p]));
                        s.events.push(visible[p]);
                        cx.notify()
                    }
                })))
        });
        key(cx, "tab");
        s.update(cx, |s, _| s.events.clear());
        for k in ["down", "down", "down", "down", "up", "shift-up", "up", "up"] {
            key(cx, k)
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [0, 2, 5, 2, 100, 0]));
    }

    struct Roving(ListFocus);
    impl gpui_kit::Global for Roving {}

    #[gpui_kit::test]
    fn focus_roves_with_the_selection_and_a_multi_selection_collapses_at_the_ends(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            if !cx.has_global::<Roving>() {
                let focus = ListFocus::new(cx);
                cx.set_global(Roving(focus))
            }
            let focus = cx.global::<Roving>().0.clone();
            let current = s.events.last().copied().filter(|i| *i < 3);
            let many = s.events.last() == Some(&9);
            let rows = (0..3).map(|i| {
                let trigger = control(("row", i), ["A", "B", "C"][i], &s.theme)
                    .w(px(200.))
                    .h(px(32.))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.events.push(i);
                        cx.notify()
                    }));
                menu(vec![MenuItem::new(["Open A", "Open B", "Open C"][i], Glyph::ArrowSquareOut, |_, _| {})])
                    .rove(current == Some(i), &focus, {
                        let view = cx.weak_entity();
                        move |cx| {
                            let _ = view.update(cx, |s, cx| {
                                s.events.push(i);
                                cx.notify()
                            });
                        }
                    })
                    .context(("row-menu", i), trigger, &s.theme)
            });
            let list = focus.row().clone();
            div().child(control("before", "Before", &s.theme)).child(
                roving(div().id("list").mt(px(40.)), &focus, current.is_some(), RowKind::Table, "List")
                    .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                        let at = if many { Some(2) } else { s.events.last().copied().filter(|i| *i < 3) };
                        if let Some(i) = arrows(at, 3).many(many).focus(&list).key(e, w, cx) {
                            s.events.push(i);
                            cx.notify()
                        }
                    }))
                    .children(rows),
            )
        });
        let shown = |cx: &mut VisualTestContext| cx.update(|w, _| ["Open A", "Open B", "Open C"].map(|label| w.try_find_by_label(label).is_some()));
        key(cx, "tab");
        key(cx, "tab");
        key(cx, "down");
        key(cx, "down");
        key(cx, "shift-f10");
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!(shown(cx), [false, true, false]);
        key(cx, "escape");
        frame(cx, std::time::Duration::from_secs(1));
        click(cx, ("row", 2usize));
        key(cx, "up");
        key(cx, "menu");
        frame(cx, std::time::Duration::from_secs(1));
        assert_eq!(shown(cx), [false, true, false]);
        key(cx, "escape");
        frame(cx, std::time::Duration::from_secs(1));
        s.update(cx, |s, cx| {
            s.events.push(9);
            cx.notify()
        });
        draw(cx);
        key(cx, "down");
        s.read_with(cx, |s, _| assert_eq!(s.events.last(), Some(&2)));
        for (selected, press, next) in [(Some(2), "up", 0), (None, "down", 2)] {
            s.update(cx, |s, cx| {
                s.events = selected.into_iter().collect();
                cx.notify()
            });
            draw(cx);
            cx.update(|w, cx| w.blur(cx));
            let row = cx.update(|w, _| w.find(("row", 1usize)).bounds().center());
            super::super::right_press(row, cx);
            frame(cx, std::time::Duration::from_secs(1));
            assert_eq!(shown(cx), [false, true, false]);
            key(cx, "escape");
            frame(cx, std::time::Duration::from_secs(1));
            key(cx, press);
            s.read_with(cx, |s, _| assert_eq!(s.events.last(), Some(&next), "{selected:?}"));
        }
    }

    struct Long(ListFocus, ScrollHandle, usize);
    impl gpui_kit::Global for Long {}

    #[gpui_kit::test]
    fn reveal_by_child_index_shows_the_selected_row(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, cx| {
            if !cx.has_global::<Long>() {
                let focus = ListFocus::new(cx);
                cx.set_global(Long(focus, ScrollHandle::new(), 0))
            }
            let Long(focus, scroll, selected) = cx.global::<Long>();
            let (focus, scroll, selected) = (focus.clone(), scroll.clone(), *selected);
            let rows = (0..12).map(|i| rove(control(("long", i), "Row", &s.theme).w(px(160.)).h(px(24.)).flex_none(), i == selected, &focus));
            let keys = (focus.clone(), scroll.clone());
            div().child(
                roving(
                    super::super::scroll("long", div().h(px(96.)).flex().flex_col(), ScrollAxis::Vertical).handle(&scroll),
                    &focus,
                    true,
                    RowKind::Table,
                    "Long",
                )
                .debug_selector(|| "long-list".into())
                .on_key_down(move |e: &KeyDownEvent, w, cx| {
                    let at = cx.global::<Long>().2;
                    if let Some(i) = arrows(Some(at), 12).reveal(&keys.1).focus(keys.0.row()).key(e, w, cx) {
                        cx.global_mut::<Long>().2 = i;
                        w.refresh()
                    }
                })
                .children(rows),
            )
        });
        click(cx, ("long", 0usize));
        for _ in 0..6 {
            key(cx, "down");
        }
        draw(cx);
        let list = cx.debug_bounds("long-list").unwrap();
        let row = cx.update(|w, _| w.find(("long", 6usize)).bounds());
        assert!(row.top() >= list.top() && row.bottom() <= list.bottom(), "row {row:?} outside {list:?}");
    }

    #[derive(Default)]
    struct Rows {
        focus: Option<ListFocus>,
        selected: Option<usize>,
        hidden: bool,
        empty: bool,
        folded: bool,
        deleted: Vec<usize>,
    }
    impl gpui_kit::Global for Rows {}

    #[gpui_kit::test]
    fn the_list_keeps_focus_for_unmounted_rows_and_action_keys_need_it(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, cx| {
            if cx.default_global::<Rows>().focus.is_none() {
                let focus = ListFocus::new(cx);
                cx.global_mut::<Rows>().focus = Some(focus)
            }
            let rows = cx.global::<Rows>();
            let focus = rows.focus.clone().unwrap();
            let shown = (0..if rows.empty { 0 } else { 3 }).filter(|i| !(rows.hidden && rows.selected == Some(*i)));
            let items = shown
                .map(|i| {
                    let selected = rows.selected == Some(i);
                    let item = div()
                        .flex()
                        .child(rove(control(("row", i), "Row", &s.theme).w(px(160.)).h(px(24.)), selected, &focus))
                        .child(control(("act", i), "Act", &s.theme).w(px(40.)).h(px(24.)));
                    folded(("fold", i), !(rows.folded && selected), item)
                })
                .collect::<Vec<_>>();
            let keys = focus.clone();
            div().child(control("before", "Before", &s.theme)).child(
                roving(
                    div().id("list").mt(px(40.)).min_h(px(24.)),
                    &focus,
                    rows.selected.is_some(),
                    RowKind::Table,
                    "List",
                )
                .on_key_down(cx.listener(move |_, e: &KeyDownEvent, w, cx| {
                    let at = cx.global::<Rows>().selected;
                    if let Some(i) = arrows(at, 3).focus(keys.row()).key(e, w, cx) {
                        cx.global_mut::<Rows>().selected = Some(i);
                        cx.notify()
                    } else if e.keystroke.key == "delete" && keys.owns(w) {
                        let rows = cx.global_mut::<Rows>();
                        rows.deleted.extend(rows.selected)
                    }
                }))
                .children(items),
            )
        });
        let set = |cx: &mut VisualTestContext, change: fn(&mut Rows)| {
            cx.update(|w, cx| {
                change(cx.global_mut::<Rows>());
                w.refresh()
            });
            draw(cx);
            draw(cx);
        };
        cx.simulate_accessibility_activation();
        key(cx, "tab");
        key(cx, "tab");
        cx.update(|w, cx| {
            let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            let list = tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .find(|n| n["element_id"] == r#"Name("list")"#)
                .unwrap();
            assert_eq!((&list["aria"]["role"], &list["aria"]["label"]), (&"Table".into(), &"List".into()));
            assert!(cx.global::<Rows>().focus.as_ref().unwrap().list.is_focused(w))
        });
        key(cx, "down");
        key(cx, "delete");
        click(cx, ("act", 2usize));
        key(cx, "delete");
        key(cx, "down");
        key(cx, "delete");
        set(cx, |r| r.hidden = true);
        key(cx, "down");
        cx.update(|_, cx| {
            assert_eq!(
                cx.global::<Rows>().selected,
                Some(2),
                "arrows reach the list while the selected row is not mounted"
            )
        });
        set(cx, |r| {
            r.hidden = false;
            r.empty = true
        });
        set(cx, |r| r.empty = false);
        key(cx, "up");
        cx.update(|_, cx| {
            let rows = cx.global::<Rows>();
            assert_eq!(rows.deleted, [0, 1], "a control inside a row keeps the list's action keys");
            assert_eq!(rows.selected, Some(1), "arrows reach the list after it was empty");
        });
        for change in [(|r| r.hidden = true) as fn(&mut Rows), |r| (r.hidden, r.folded) = (false, true)] {
            set(cx, change);
            cx.update(|w, cx| w.blur(cx));
            key(cx, "tab");
            key(cx, "tab");
            cx.update(|w, cx| {
                assert!(
                    cx.global::<Rows>().focus.as_ref().unwrap().list.is_focused(w),
                    "Tab enters a list whose selected row is not mounted"
                )
            });
        }
        set(cx, |r| r.folded = true);
        cx.update(|w, cx| {
            assert!(
                cx.global::<Rows>().focus.as_ref().unwrap().list.is_focused(w),
                "a folding selected row hands focus to its list"
            )
        });
        key(cx, "down");
        cx.update(|_, cx| assert_eq!(cx.global::<Rows>().selected, Some(2)));
    }
}
