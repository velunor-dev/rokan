//! A choice with a `brief` title shows that while the list is closed.
//! Choices that follow each other with the same `group` stand below its name, a line apart from what is above them.
//! `tag_trigger` is the trigger of a menu that picks several: what is picked stands in it as tags that wrap, each with a
//! button to take it out. A press on a tag never opens the menu, and Enter and Space stay with its button.
use super::*;
use std::rc::Rc;

pub(crate) fn dropdown(
    label: impl Into<SharedString>,
    choices: Vec<Choice>,
    selected: usize,
    t: &Theme,
    change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> ActionMenu {
    let label = label.into();
    let disabled = choices.iter().all(|c| !c.enabled);
    let trigger = dropdown_trigger(label.clone(), choices.get(selected), disabled, t);
    let change = Rc::new(change);
    let (mut items, mut separators, mut group, mut row) = (vec![], vec![], None, 0);
    for (i, c) in choices.into_iter().enumerate() {
        if c.group != group {
            if i > 0 {
                separators.push(items.len())
            }
            items.extend(c.group.clone().map(MenuItem::header));
            group = c.group
        }
        if i == selected {
            row = items.len()
        }
        let change = change.clone();
        let pick = move |w: &mut Window, cx: &mut App| change(&i, w, cx);
        let mut item = match c.icon {
            Some(g) => MenuItem::choice_with_icon(c.title, g, i == selected, pick),
            None => MenuItem::choice(c.title, i == selected, pick),
        }
        .disabled(!c.enabled);
        item.shortcut = c.detail.map(|d| d.to_string());
        items.push(item)
    }
    let mut list = menu(items)
        .separators(separators)
        .selected(row)
        .action((ElementId::from(label), "choices"), trigger, t);
    list.fit = true;
    list
}

fn trigger_face(label: SharedString, disabled: bool, t: &Theme) -> base::Button {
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
}
fn trigger_caret(t: &Theme) -> gpui_kit::Svg {
    icon(Glyph::CaretDown, px(t.metrics.icon_small), t.color(TextSecondary)).flex_none()
}

pub(crate) fn dropdown_trigger(label: SharedString, choice: Option<&Choice>, disabled: bool, t: &Theme) -> base::Button {
    trigger_face(label, disabled, t)
        .when_some(choice.and_then(|c| c.icon), |e, g| {
            e.child(icon(g, px(t.metrics.icon_small), t.color(Icon)).flex_none())
        })
        .when_some(choice.and_then(|c| c.status), |e, status| e.child(status_dot("status", status, t)))
        .child(
            div()
                .flex_auto()
                .min_w_0()
                .truncate()
                .debug_selector(|| "dropdown-title".into())
                .children(choice.map(|c| c.brief.as_ref().unwrap_or(&c.title).clone())),
        )
        .child(trigger_caret(t))
}

pub(crate) fn tag_trigger(
    label: SharedString,
    hint: SharedString,
    tags: Vec<SharedString>,
    disabled: bool,
    t: &Theme,
    remove: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> base::Button {
    let m = &t.metrics;
    let value = tags.join(", ");
    let remove = Rc::new(remove);
    let inside = if tags.is_empty() {
        div().px(px(m.spacing[0])).text_color(t.color(TextTertiary)).child(hint)
    } else {
        let tag = |(i, name): (usize, SharedString)| {
            let remove = remove.clone();
            let title = rokan_app::i18n::label_args("ui-remove-named".into(), [("name".into(), name.to_string())].into());
            let press = |_: &gpui_kit::MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
            let face = super::tag(name, t).min_w_0().gap(px(m.spacing[0]));
            face.on_mouse_down(gpui_kit::MouseButton::Left, press).child(
                icon_button(title, Glyph::X, IconButtonSize::Inline)
                    .id(("remove-tag", i))
                    .look(IconLook::Bare)
                    .frame(m.h20, m.radius)
                    .disabled(disabled)
                    .on_click(move |_, w, cx| remove(&i, w, cx))
                    .build(t),
            )
        };
        div()
            .flex()
            .flex_wrap()
            .gap(px(m.spacing[0]))
            .key_context("PopoverContent")
            .children(tags.into_iter().enumerate().map(tag))
    };
    trigger_face(label, disabled, t)
        .aria_value(value)
        .w_full()
        .h_auto()
        .min_h(px(m.h32))
        .p(px(m.spacing[0] - m.separator))
        .pr(px(m.spacing[2]))
        .child(inside.flex_1().min_w_0())
        .child(trigger_caret(t))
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
    fn grouped_choices_stand_below_their_name(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let choices = [("Dark", None), ("Mocha", Some("Catppuccin")), ("Latte", Some("Catppuccin")), ("Own", None)]
                .map(|(title, group)| Choice::new(title).group(group.map(str::to_owned)));
            let change = cx.listener(|s, i: &usize, _, _| s.events.push(*i));
            div().child(dropdown("Theme", choices.into(), 2, &s.theme, change))
        });
        click(cx, "Theme");
        frame(cx, std::time::Duration::from_secs(1));
        cx.update(|w, _| {
            for (i, label, checked) in [
                (0usize, "Dark", Some(false)),
                (1, "Catppuccin", None),
                (2, "Mocha", Some(false)),
                (3, "Latte", Some(true)),
                (4, "Own", Some(false)),
            ] {
                let row = w.find(("menu-item", i));
                assert_eq!((row.label(), row.checked()), (Some(label), checked));
            }
            assert_eq!(w.find(("menu-item", 3usize)).selected(), Some(true));
        });
        key(cx, "up");
        key(cx, "up");
        key(cx, "enter");
        s.read_with(cx, |s, _| assert_eq!(s.events, [0], "the name is passed over"));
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

    struct Store(Entity<crate::bridge::Store>);
    impl gpui_kit::Global for Store {}

    #[gpui_kit::test]
    fn several_are_ticked_while_the_menu_stays_open(cx: &mut TestAppContext) {
        let store = crate::bridge::loaded_hosts(cx, rokan_app::backend::mock::MockScenario::Showcase);
        cx.set_global(Store(store));
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let owner = cx.weak_entity();
            let toggle = move |i: usize, cx: &mut App| {
                let _ = owner.update(cx, |s, cx| {
                    match s.events.iter().position(|on| *on == i) {
                        Some(at) => drop(s.events.remove(at)),
                        None => s.events.push(i),
                    }
                    cx.notify()
                });
            };
            const NAMES: [&str; 3] = ["web-01", "web-02", "db-01"];
            let picked = s.events.clone();
            let tags = picked.iter().map(|i| NAMES[*i].into()).collect();
            let (chosen, out) = (picked.clone(), toggle.clone());
            let trigger = tag_trigger("Hosts".into(), "Pick hosts".into(), tags, false, &s.theme, move |at, _, cx| {
                out(chosen[*at], cx)
            });
            let store = cx.global::<Store>().0.clone();
            let menu = deferred_menu("hosts", trigger, 0, store, cx, move || {
                let item = |(i, name): (usize, &&'static str)| {
                    let toggle = toggle.clone();
                    MenuItem::choice(*name, picked.contains(&i), move |_, cx| toggle(i, cx)).stays()
                };
                NAMES.iter().enumerate().map(item).collect()
            });
            div().child(div().w(px(160.)).child(menu))
        });
        let picked = |cx: &mut VisualTestContext| s.read_with(cx, |s, _| s.events.clone());
        let open = |cx: &mut VisualTestContext| cx.update(|w, _| w.try_find(("menu-item", 0usize)).is_some());
        let height = |cx: &mut VisualTestContext| cx.update(|w, _| w.find("Hosts").bounds().size.height);
        let single = height(cx);
        click(cx, "Hosts");
        frame(cx, std::time::Duration::from_secs(1));
        for (press, want) in [
            ("enter", vec![0]),
            ("down", vec![0]),
            ("space", vec![0, 1]),
            ("down", vec![0, 1]),
            ("enter", vec![0, 1, 2]),
        ] {
            key(cx, press);
            assert_eq!(picked(cx), want, "{press}");
            assert!(open(cx), "{press}");
        }
        click(cx, ("menu-item", 1usize));
        assert_eq!(picked(cx), [0, 2]);
        click(cx, ("menu-item", 1usize));
        assert!(open(cx) && height(cx) > single, "tags wrap");
        cx.simulate_click(point(px(600.), px(400.)), Default::default());
        crate::shot::finish_frames(cx);
        assert!(!open(cx));
        click(cx, ("remove-tag", 0usize));
        crate::shot::finish_frames(cx);
        assert_eq!((picked(cx), open(cx)), (vec![2, 1], false), "a tag goes without opening the menu");
    }
}
