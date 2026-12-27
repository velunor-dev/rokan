//! Mirrors KeyValueLine.swift. GPUI's middle ellipsis reserves two thirds for the prefix.
//! Both builders accept .text_color(t.color(StatusWarn)) on the row to tint only the value.
//! `key_value_tail` ends the value with a short text of its own colour, both spoken and copied as one line.
//! container_query has no intrinsic size: give the field row height and cache the middle value's natural width for
//! auto-sized parents. text_width caches a natural width per text, font and size, in the caller's element state, so
//! two callers sharing an id re-measure every frame: table cells take ("cell", column index). ui::clipped compares the
//! unrounded width with its box, and shows the full text whenever `shown` displays another form of it.
//! Keep the truncating block inside the alignment flexbox so the text receives a width constraint.
//! Use a cached half-width suffix with end truncation so selection retains the original value.
use super::*;
use gpui_kit::{LineWrapper, Pixels, TextOverflow, TruncateFrom, container_query};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Truncation {
    Tail,
    Middle,
    Head,
}

fn middle_suffix(value: &str, width: Pixels, wrapper: &mut LineWrapper) -> SharedString {
    match wrapper.truncation_range(value, width / 2., "", TruncateFrom::Start) {
        Some(cut) => format!("…{}", &value[cut.end..]).into(),
        None => "…".into(),
    }
}

pub(crate) fn middle_overflow(value: &SharedString, width: Pixels, size: Pixels, w: &mut Window, cx: &App) -> TextOverflow {
    let key = (value.clone(), width, w.text_style().font(), size);
    let suffix = w.with_global_id("suffix".into(), |id, w| {
        w.with_element_state(id, |cached: Option<(_, SharedString)>, _| {
            let suffix = match cached {
                Some((old, suffix)) if old == key => suffix,
                _ => middle_suffix(value, width, &mut cx.text_system().line_wrapper(key.2.clone(), size)),
            };
            (suffix.clone(), (key, suffix))
        })
    });
    TextOverflow::Truncate(suffix)
}

#[cfg(test)]
thread_local! {
    pub(crate) static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
pub(super) fn text_width(text: &SharedString, size: Pixels, w: &mut Window) -> Pixels {
    let key = (text.clone(), w.text_style().font(), size);
    w.with_global_id("width".into(), |id, w| {
        w.with_element_state(id, |cached: Option<(_, Pixels)>, w| {
            let width = match cached {
                Some((old, width)) if old == key => width,
                _ => {
                    #[cfg(test)]
                    MEASURED.set(MEASURED.get() + 1);
                    w.text_system()
                        .layout_line(text.clone(), size, &[w.text_style().to_run(text.len())], None)
                        .width
                }
            };
            (width, (key, width))
        })
    })
}

pub(crate) fn middle_text(value: SharedString, size: Pixels, right: bool, text: gpui_kit::Div) -> impl IntoElement + Styled {
    container_query(move |bounds, w, cx| {
        div()
            .size_full()
            .flex()
            .items_center()
            .when(right, |e| e.justify_end())
            .child(text.min_w_0().truncate().text_overflow(middle_overflow(&value, bounds.width, size, w, cx)))
    })
    .min_w_0()
}

pub fn key_value_line(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    value: impl Into<SharedString>,
    mono: bool,
    t: &Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    key_value_line_with_truncation(id, title, value, mono, Truncation::Middle, t)
}

pub fn key_value_line_with_truncation(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    value: impl Into<SharedString>,
    mono: bool,
    mode: Truncation,
    t: &Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let value = value.into();
    let content = base::SelectableText::new("value", value.clone());
    row(id.into(), title.into(), value, mono, mode, t, content)
}

pub fn key_value_tail(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    value: impl Into<SharedString>,
    tail: impl Into<SharedString>,
    ink: crate::theme::ThemeColorName,
    t: &Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let tail = tail.into();
    let lead = format!("{} · ", value.into());
    let line = SharedString::from(format!("{lead}{tail}"));
    let colored = gpui_kit::HighlightStyle {
        color: Some(t.color(ink)),
        ..Default::default()
    };
    let text = base::SelectableText::new("value", line.clone()).highlights([(lead.len()..line.len(), colored)]);
    row(id.into(), title.into(), line, false, Truncation::Tail, t, text)
}

fn row(
    id: SharedString,
    title: SharedString,
    value: SharedString,
    mono: bool,
    mode: Truncation,
    t: &Theme,
    content: impl IntoElement + 'static,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let (value_id, title_id) = (id.clone(), id.clone());
    let field = div()
        .font_features(numeric())
        .debug_selector(move || format!("value-{value_id}"))
        .flex()
        .items_center()
        .justify_end()
        .h(px(t.metrics.h28))
        .when(mono, |e| e.font_family(t.terminal_family.clone()))
        .child(match mode {
            Truncation::Middle => Middle(value.clone(), px(t.metrics.body), div().child(content)).into_any_element(),
            _ => div()
                .min_w_0()
                .truncate()
                .when(mode == Truncation::Head, |e| e.text_ellipsis_start())
                .child(content)
                .into_any_element(),
        });
    div()
        .flex()
        .items_center()
        .w_full()
        .min_w_0()
        .gap(px(t.metrics.spacing[5]))
        .h(px(t.metrics.h28))
        .text_size(px(t.metrics.body))
        .text_color(t.color(Text))
        .id(id.clone())
        .aria_label(format!("{title} {value}"))
        .child(
            div()
                .flex_none()
                .text_color(t.color(TextTertiary))
                .debug_selector(move || format!("title-{title_id}"))
                .child(title),
        )
        .child(clip(id, value, field, t).flex_auto().min_w_0())
}

#[derive(IntoElement)]
struct Middle(SharedString, Pixels, gpui_kit::Div);

impl RenderOnce for Middle {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        let Self(original, size, text) = self;
        let width = text_width(&original, size, w);
        middle_text(original, size, true, text).w(width.ceil())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use gpui_kit::{StyledText, TextLayout};

    #[derive(IntoElement)]
    struct Probe(StyledText, gpui_kit::Hsla);

    impl RenderOnce for Probe {
        fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
            assert_eq!(w.text_style().color, self.1);
            self.0
        }
    }

    struct Case {
        auto: bool,
        width: f32,
        mode: Truncation,
        value: SharedString,
        layout: TextLayout,
    }
    impl gpui_kit::Global for Case {}

    #[gpui_kit::test]
    fn key_value_spacing_and_truncation(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |f, cx| {
            let Some(case) = cx.try_global::<Case>() else { return div() };
            let (auto, width, mode, value) = (case.auto, px(case.width), case.mode, case.value.clone());
            let probe = StyledText::new(value.clone());
            cx.global_mut::<Case>().layout = probe.layout().clone();
            let column = || {
                if auto { div().flex().max_w(width) } else { div().flex().flex_col().w(width) }
            };
            let actual = key_value_line_with_truncation("actual", "Name", value.clone(), auto, mode, &f.theme);
            let color = f.theme.color(if auto { StatusWarn } else { Text });
            let measured = super::row("probe".into(), "Name".into(), value, auto, mode, &f.theme, Probe(probe, color));
            let actual = actual.when(auto, |e| e.text_color(color));
            let measured = measured.when(auto, |e| e.text_color(color));
            div()
                .child(column().child(actual.debug_selector(|| "row".into())))
                .child(column().child(measured))
        });
        for auto in [false, true] {
            for mode in [Truncation::Tail, Truncation::Middle, Truncation::Head] {
                for (value, width) in [("abc", 220.), ("test-worker-01", 126.), ("abcdefghijklmnopqrstuvwxyz0123456789", 220.)] {
                    view.update(cx, |_, cx| {
                        cx.set_global(Case {
                            auto,
                            mode,
                            width,
                            value: value.into(),
                            layout: TextLayout::default(),
                        });
                        cx.notify();
                    });
                    draw(cx);
                    let row = cx.debug_bounds("row").unwrap();
                    let title = cx.debug_bounds("title-actual").unwrap();
                    let field = cx.debug_bounds("value-actual").unwrap();
                    assert!(!field.is_empty() && row.intersect(&field) == field, "auto={auto} {field:?} {row:?}");
                    if auto && value == "abc" {
                        assert!(row.size.width < px(width));
                    } else {
                        assert_eq!(row.size.width, px(width));
                    }
                    assert_eq!(field.right(), row.right());
                    assert_eq!(field.left() - title.right(), px(24.));
                    let hit = point(field.right() - px(6.), field.center().y);
                    cx.simulate_mouse_move(hit, None, Default::default());
                    assert!(cx.update(|w, cx| base::TextSelection::is_selectable_at(hit, w, cx)), "{field:?}");
                    let layout = cx.update(|_, cx| cx.global::<Case>().layout.clone());
                    let bounds = layout.bounds();
                    let probe = cx.debug_bounds("value-probe").unwrap();
                    assert_eq!(probe.size, field.size);
                    assert_eq!(bounds.intersect(&probe), bounds);
                    assert_eq!(bounds.right(), probe.right());
                    let shown = layout.text();
                    assert!(!bounds.is_empty() && !shown.is_empty(), "auto={auto} {shown:?} {bounds:?}");
                    if value == "abc" {
                        assert_eq!(shown, value);
                    } else {
                        let (left, right) = shown.split_once('…').unwrap_or_else(|| panic!("auto={auto} {bounds:?} {shown}"));
                        assert!(value.starts_with(left) && value.ends_with(right), "{shown}");
                        if mode == Truncation::Middle {
                            assert!(left.len().abs_diff(right.len()) <= 2, "{shown}");
                        }
                        assert_eq!(left.is_empty(), mode == Truncation::Head, "{shown}");
                        assert_eq!(right.is_empty(), mode == Truncation::Tail, "{shown}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_tail_keeps_its_own_color() {
        let (theme, drawn) = sprites(|t| key_value_tail("due", "Due", "2027", "8 days", StatusWarn, t));
        let of = |name| drawn.iter().filter(|(color, _)| *color == theme.color(name)).count();
        assert_eq!((of(Text), of(StatusWarn)), ("2027 · ".chars().count(), "8 days".len()));
    }
}
