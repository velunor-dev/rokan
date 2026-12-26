//! The one way to fill and read a text field (clippy.toml rejects InputBaseState::set_value and value elsewhere).
//! gpui-base's single-line input drops line breaks and tabs from any text it is given, set_value included, so a form
//! that fills a field from stored data and reads every field back on save would rewrite a value the user never touched
//! (a cron command with a tab, a secret, a host note with line breaks, a remote name, a PEM key). The native
//! NSTextField keeps these characters and only draws them at zero width. fill_input keeps the original only when the
//! field shows something else, and input_value and input_secret return it while the field still shows exactly that, so
//! typing a character and deleting it changes nothing; any other text is the user's edit and is returned as shown.
//! The original lives in an app global keyed by the input's entity id rather than beside each field, so the ~120 fill
//! sites and the forms that own them keep their types; an observe_release drops it with the entity. Ordinary values
//! store nothing, and reading a field without an entry costs one map lookup plus the field's own value.
//! Originals are Zeroizing: a later fill, including the "" with which forms clear a masked field on submit, dismissal
//! and lock, wipes the copy, and so does the entity's release. Masked fields are read through input_secret, and their
//! emptiness through input_is_empty, so the value never lands in a plain SharedString.
//! shortcut: an edited field loses hidden line breaks and tabs, upgrade when gpui-base's single-line input can hold them
use super::*;
use base::input::{InputBaseState, InputModeKind};
use gpui_kit::EntityId;
use rokan_app::app::Zeroizing;
use std::collections::HashMap;

#[derive(Default)]
struct Filled(HashMap<EntityId, Option<[Zeroizing<String>; 2]>>);
impl gpui_kit::Global for Filled {}

#[allow(clippy::disallowed_methods)]
pub fn fill_input<M: InputModeKind>(input: &Entity<InputBaseState<M>>, value: impl Into<SharedString>, w: &mut Window, cx: &mut App) {
    let value = value.into();
    input.update(cx, |i, cx| i.set_value(&value, w, cx));
    let shown = input.read(cx).text();
    let kept = (*shown != *value).then(|| [Zeroizing::new(value.to_string()), Zeroizing::new(String::from(shown))]);
    let id = input.entity_id();
    let filled = &mut cx.default_global::<Filled>().0;
    match (filled.get_mut(&id), kept) {
        (Some(slot), kept) => *slot = kept,
        (None, None) => {}
        (None, kept) => {
            filled.insert(id, kept);
            cx.observe_release(input, move |_, cx| {
                cx.default_global::<Filled>().0.remove(&id);
            })
            .detach()
        }
    }
}

fn original<'a, M: InputModeKind>(input: &Entity<InputBaseState<M>>, cx: &'a App) -> Option<&'a str> {
    let [original, shown] = cx.try_global::<Filled>()?.0.get(&input.entity_id())?.as_ref()?;
    (*input.read(cx).text() == **shown).then_some(original.as_str())
}

#[allow(clippy::disallowed_methods)]
pub fn input_value<M: InputModeKind>(input: &Entity<InputBaseState<M>>, cx: &App) -> SharedString {
    original(input, cx).map_or_else(|| input.read(cx).value(), SharedString::new)
}

pub fn input_secret<M: InputModeKind>(input: &Entity<InputBaseState<M>>, cx: &App) -> Zeroizing<String> {
    Zeroizing::new(original(input, cx).map_or_else(|| String::from(input.read(cx).text()), str::to_owned))
}

pub fn input_is_empty<M: InputModeKind>(input: &Entity<InputBaseState<M>>, cx: &App) -> bool {
    original(input, cx).map_or_else(|| input.read(cx).text().len() == 0, str::is_empty)
}

#[cfg(test)]
fn kept(id: EntityId, cx: &App) -> Option<bool> {
    cx.try_global::<Filled>()?.0.get(&id).map(Option::is_some)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;

    fn typed(cx: &mut VisualTestContext, text: &str) {
        cx.update(|w, cx| w.input(text, cx));
        draw(cx)
    }

    #[gpui_kit::test]
    fn an_unedited_field_returns_what_it_was_filled_with(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| div().child(text_input(&s.input, &s.theme).build()));
        let input = s.read_with(cx, |s, _| s.input.clone());
        key(cx, "tab");
        cx.update(|w, cx| fill_input(&input, "a\tb\nc", w, cx));
        cx.update(|_, cx| {
            assert_eq!(String::from(input.read(cx).text()), "abc");
            assert_eq!(input_value(&input, cx), "a\tb\nc");
        });
        typed(cx, "x");
        key(cx, "backspace");
        cx.update(|_, cx| assert_eq!(input_value(&input, cx), "a\tb\nc"));
        typed(cx, "x");
        cx.update(|_, cx| assert_eq!(input_value(&input, cx), "abcx"));
        cx.update(|w, cx| fill_input(&input, "a\tb\nc", w, cx));
        cx.update(|w, cx| fill_input(&input, "abc", w, cx));
        cx.update(|_, cx| assert_eq!(input_value(&input, cx), "abc"));
    }

    #[gpui_kit::test]
    fn a_masked_field_keeps_its_original_until_the_form_clears_it(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |_, _| div());
        let input = cx.update(|w, cx| input_state("Secret", "", true, w, cx));
        let id = input.entity_id();
        cx.update(|w, cx| fill_input(&input, "p\tw\n", w, cx));
        cx.update(|_, cx| {
            assert_eq!(*input_secret(&input, cx), "p\tw\n");
            assert_eq!(input_value(&input, cx), "p\tw\n");
            assert_eq!(super::kept(id, cx), Some(true));
        });
        cx.update(|w, cx| fill_input(&input, "\t", w, cx));
        cx.update(|_, cx| assert!(input.read(cx).text().len() == 0 && !input_is_empty(&input, cx)));
        cx.update(|w, cx| fill_input(&input, "", w, cx));
        cx.update(|_, cx| {
            assert!(input_is_empty(&input, cx));
            assert_eq!(*input_secret(&input, cx), "");
            assert_eq!(super::kept(id, cx), Some(false));
        });
        cx.update(|w, cx| fill_input(&input, "p\tw\n", w, cx));
        drop(input);
        draw(cx);
        cx.update(|_, cx| assert_eq!(super::kept(id, cx), None));
    }
}
