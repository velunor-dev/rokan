use super::*;
pub fn seg_control(
    id: &'static str,
    choices: Vec<Choice>,
    selected: usize,
    size: ControlSize,
    t: &Theme,
    change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Strip {
    super::tabs::choices_bar(id, choices, selected, Some(size), t, change)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn seg_control_selects_one(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            div().child(seg_control(
                "View",
                vec![Choice::new("List"), Choice::new("Grid")],
                s.events.last().copied().unwrap_or(0),
                ControlSize::Regular,
                &s.theme,
                cx.listener(|s, i: &usize, _, cx| {
                    s.events.push(*i);
                    cx.notify()
                }),
            ))
        });
        click(cx, ("View", 1usize));
        cx.update(|w, _| {
            assert_eq!(w.find_by_label("List").selected(), Some(false));
            assert_eq!(w.find_by_label("Grid").selected(), Some(true));
        });
        s.read_with(cx, |s, _| assert_eq!(s.events, [1]));
    }
}
