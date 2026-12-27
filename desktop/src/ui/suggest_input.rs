//! A text field with a list of values used before at its end. Picking one fills the field and hands the text to `pick`,
//! as filling a field announces no change. Without values the button is left out.
use super::*;
use base::input::InputState;
use std::rc::Rc;

pub fn suggest_input<'a>(
    input: &'a Entity<InputState>,
    list: impl Into<SharedString>,
    values: &[String],
    t: &'a Theme,
    cx: &App,
    pick: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> TextInput<'a> {
    let field = text_input(input, t);
    if values.is_empty() {
        return field;
    }
    let current = input_value(input, cx);
    let pick = Rc::new(pick);
    let items = values.iter().map(|value| {
        let (input, pick, text) = (input.clone(), pick.clone(), value.clone());
        MenuItem::choice(value.clone(), *value == *current, move |w, cx| {
            fill_input(&input, text.clone(), w, cx);
            pick(&text, w, cx)
        })
    });
    let trigger = icon_button(list, Glyph::CaretDown, IconButtonSize::Inline)
        .id("suggestions")
        .look(IconLook::Bare)
        .disabled(!input.read(cx).is_editable())
        .trigger(t);
    let mut menu = menu(items.collect()).action(("suggestions", input.entity_id()), trigger, t);
    menu.anchor = gpui_kit::Anchor::TopRight;
    field.trailing(menu)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;

    #[gpui_kit::test]
    fn a_value_used_before_fills_the_field(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let values: &[String] = if s.events.is_empty() { &["Hetzner".into(), "Vultr".into()] } else { &[] };
            let owner = cx.entity();
            let field = suggest_input(&s.input, "Used before", values, &s.theme, cx, move |text, _, cx| {
                let text = text.to_owned();
                owner.update(cx, |s, _| s.submitted = text.into())
            });
            div().child(field.build())
        });
        key(cx, "tab");
        click(cx, "suggestions");
        frame(cx, std::time::Duration::from_secs(1));
        key(cx, "down");
        key(cx, "down");
        key(cx, "enter");
        s.read_with(cx, |s, cx| {
            assert_eq!((s.submitted.as_str(), input_value(&s.input, cx).as_str()), ("Vultr", "Vultr"))
        });
        cx.update(|w, _| assert_eq!(w.find_by_label("Name").focused(), Some(true), "typing goes on"));
        s.update(cx, |s, cx| {
            s.events.push(0);
            cx.notify()
        });
        draw(cx);
        cx.update(|w, _| assert!(w.try_find("suggestions").is_none(), "nothing to suggest"));
    }
}
