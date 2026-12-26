//! A few ways to do one thing, each with a line that explains it or says why it is disabled; that line is read out with the
//! option. `base::RadioGroup` owns the single tab stop, the arrow keys, which select and skip what is disabled, and the
//! radio semantics. The look is that of a segment control set upright.
use super::*;

pub fn option_list(
    id: &'static str,
    label: impl Into<SharedString>,
    options: Vec<Choice>,
    selected: Option<usize>,
    t: &Theme,
    change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> base::RadioGroup {
    let m = &t.metrics;
    let change = std::rc::Rc::new(change);
    let count = options.len();
    let options = options.into_iter().enumerate().map(|(i, option)| {
        let on = selected == Some(i);
        let change = change.clone();
        let (title, line) = match (on, option.enabled) {
            (true, _) => (TextEmphasis, TextSelected),
            (_, true) => (TextSecondary, TextTertiary),
            _ => (TextDisabled, TextTertiary),
        };
        let radio = base::Radio::new((id, i))
            .checked(on)
            .disabled(!option.enabled)
            .set_position(i + 1, count)
            .accessibility_label(option.title.clone())
            .when_some(option.detail.clone(), |e, text| e.aria_description(text))
            .on_change(move |_, _, w, cx| change(&i, w, cx))
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .min_h(px(m.h44))
            .px(px(m.spacing[2]))
            .py(px(m.accent_line))
            .rounded(px(m.radius_mark))
            .text_size(px(m.body))
            .text_color(t.color(title))
            .when(on, |e| raised(e.bg(t.color(SelectionSegment)).font_weight(SEMIBOLD), t, false, true))
            .when(!on && option.enabled, |e| hover_fill(e, t.color(HoverRow), None, t))
            .child(option.title)
            .children(option.detail.map(|text| {
                div()
                    .debug_selector(move || format!("{id}-line-{i}"))
                    .font_weight(FontWeight::NORMAL)
                    .text_size(px(m.caption))
                    .text_color(t.color(line))
                    .child(text)
            }));
        focus_ring(radio, t)
    });
    base::RadioGroup::new(id)
        .aria_label(label.into())
        .flex()
        .flex_col()
        .gap(px(m.accent_line))
        .p(px(m.accent_line))
        .rounded(px(m.radius))
        .bg(t.color(Hairline))
        .children(options)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[gpui_kit::test]
    fn arrows_select_options_and_skip_a_disabled_one_which_says_why(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let options = [("Tunnel", "Fast", false), ("Relay", "Not installed", true), ("Plain", "Open", false)];
            let options = options.map(|(title, line, off)| Choice::new(title).detail(line).disabled(off)).into();
            div()
                .child(option_list(
                    "ways",
                    "Way",
                    options,
                    s.events.last().copied(),
                    &s.theme,
                    cx.listener(|s, i: &usize, _, cx| {
                        s.events.push(*i);
                        cx.notify()
                    }),
                ))
                .child(control("after", "After", &s.theme))
        });
        frame(cx, std::time::Duration::ZERO);
        for (press, focus, events) in [
            ("tab", ("ways", 0usize), vec![]),
            ("down", ("ways", 2), vec![2]),
            ("down", ("ways", 0), vec![2, 0]),
            ("up", ("ways", 2), vec![2, 0, 2]),
        ] {
            key(cx, press);
            frame(cx, std::time::Duration::ZERO);
            cx.update(|w, _| assert_eq!(w.find(focus).focused(), Some(true), "{press}"));
            s.read_with(cx, |s, _| assert_eq!(s.events, events));
        }
        cx.update(|w, _| {
            let off = w.find(("ways", 1usize));
            assert_eq!((off.disabled(), off.description()), (Some(true), Some("Not installed")));
            assert_eq!(off.role(), Some(gpui_kit::Role::RadioButton));
            assert_eq!(w.find(("ways", 2usize)).selected(), Some(true));
        });
        key(cx, "tab");
        cx.update(|w, _| assert_eq!(w.find("after").focused(), Some(true), "the list is one tab stop"));
        click(cx, ("ways", 1usize));
        s.read_with(cx, |s, _| assert_eq!(s.events, [2, 0, 2]));
    }
}
