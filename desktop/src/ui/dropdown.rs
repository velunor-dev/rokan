use super::*;
use std::rc::Rc;

pub fn dropdown(
    label: impl Into<SharedString>,
    choices: Vec<Choice>,
    selected: usize,
    t: &Theme,
    change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    let disabled = choices.iter().all(|c| !c.enabled);
    let trigger = dropdown_trigger(label.clone(), choices.get(selected), disabled, t);
    let change = Rc::new(change);
    let items = choices
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let change = change.clone();
            let pick = move |w: &mut Window, cx: &mut App| change(&i, w, cx);
            let mut item = match c.icon {
                Some(g) => MenuItem::choice_with_icon(c.title, g, i == selected, pick),
                None => MenuItem::choice(c.title, i == selected, pick),
            }
            .disabled(!c.enabled);
            item.shortcut = c.detail.map(|d| d.to_string());
            item
        })
        .collect();
    let mut list = menu(items).selected(selected).action((ElementId::from(label), "choices"), trigger, t);
    list.fit = true;
    list
}

pub(crate) fn dropdown_trigger(label: SharedString, choice: Option<&Choice>, disabled: bool, t: &Theme) -> base::Button {
    let m = &t.metrics;
    control(label.clone(), label.clone(), t)
        .disabled(disabled)
        .h(px(m.h32))
        .justify_start()
        .items_center()
        .px(px(m.spacing[2]))
        .gap(px(m.spacing[2]))
        .rounded(px(m.radius))
        .bg(t.color(Field))
        .border(px(m.separator))
        .border_color(t.color(Border))
        .text_color(t.color(TextEmphasis))
        .text_size(px(m.body))
        .styles(|s| s.selected(|s| s.bg(t.color(PanelRaised))).disabled(|s| s.opacity(m.disabled_opacity)))
        .map(|e| hover_fill(e, t.color(PanelRaised), None, t))
        .when_some(choice.and_then(|c| c.icon), |e, g| {
            e.child(icon(g, px(m.icon_small), t.color(Icon)).flex_none())
        })
        .when_some(choice.and_then(|c| c.status), |e, status| e.child(status_dot("status", status, t)))
        .child(
            div()
                .flex_auto()
                .min_w_0()
                .truncate()
                .debug_selector(|| "dropdown-title".into())
                .children(choice.map(|c| c.title.clone())),
        )
        .child(icon(Glyph::CaretDown, px(m.icon_small), t.color(TextSecondary)).flex_none())
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn dropdown_selects_and_closes(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            div().w(px(s.theme.metrics.sidebar_width)).child(dropdown(
                "Region",
                vec![Choice::new("West"), Choice::new("East")],
                s.events.last().copied().unwrap_or(0),
                &s.theme,
                cx.listener(|s, i: &usize, _, cx| {
                    s.events.push(*i);
                    cx.notify();
                }),
            ))
        });
        let title = cx.debug_bounds("dropdown-title").unwrap();
        cx.update(|w, cx| {
            let m = &s.read(cx).theme.metrics;
            let trigger = w.find("Region").bounds();
            assert_eq!(title.left() - trigger.left(), px(m.spacing[2] + m.separator));
            assert_eq!(trigger.right() - title.right(), px(2. * m.spacing[2] + m.icon_small + m.separator));
        });
        click(cx, "Region");
        click(cx, ("menu-item", 1usize));
        cx.update(|w, _| assert!(w.try_find(("menu-item", 1usize)).is_none()));
        s.read_with(cx, |s, _| assert_eq!(s.events, [1]));
    }

    #[gpui_kit::test]
    fn icon_choices_stay_checked(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            div().child(dropdown(
                "Platform",
                vec![Choice::new("Cloud").icon(Glyph::Cloud), Choice::new("Key").icon(Glyph::Key)],
                1,
                &s.theme,
                |_, _, _| {},
            ))
        });
        click(cx, "Platform");
        frame(cx, std::time::Duration::from_secs(1));
        cx.update(|w, _| {
            for (i, checked) in [(0usize, false), (1, true)] {
                let row = w.find(("menu-item", i));
                assert_eq!((row.role(), row.checked()), (Some(gpui_kit::Role::MenuItemCheckBox), Some(checked)));
            }
        });
    }

    #[gpui_kit::test]
    fn select_lists_span_their_trigger(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let mut list = menu(vec![MenuItem::choice("West", true, |_, _| {})]).selected(0).action(
                "region-menu",
                dropdown_trigger("Region".into(), None, false, &s.theme).w(px(400.)),
                &s.theme,
            );
            list.fit = true;
            div().child(list)
        });
        click(cx, "Region");
        frame(cx, std::time::Duration::from_secs(1));
        cx.update(|w, cx| {
            let m = &s.read(cx).theme.metrics;
            let row = w.find(("menu-item", 0usize)).bounds().size.width;
            assert_eq!(row, px(400. - 2. * (m.spacing[0] + m.separator)));
        });
    }
}
