//! Mirrors RokanViews/LanguagePicker.swift.
use crate::{bridge::Store, ui};
use gpui_kit::{App, IntoElement, Window};
use rokan_app::i18n::{LanguageChoice, current_language, t};
pub struct LanguagePicker;
impl LanguagePicker {
    pub fn render<F: Fn(&LanguageChoice, &mut Window, &mut App) + 'static>(s: &Store, system: bool, pick: F) -> gpui_kit::AnyElement {
        Self::choices(s, system.then_some(&s.settings().language), pick)
    }
    pub fn choices(s: &Store, preference: Option<&LanguageChoice>, pick: impl Fn(&LanguageChoice, &mut Window, &mut App) + 'static) -> gpui_kit::AnyElement {
        let mut values = vec![];
        let mut choices = vec![];
        if preference.is_some() {
            values.push(LanguageChoice::System);
            choices.push(ui::Choice::new(t("ui-language-system")));
        }
        for lang in &s.settings().languages {
            values.push(LanguageChoice::Tag { tag: lang.tag.clone() });
            choices.push(ui::Choice::new(lang.name.clone()));
        }
        let current = preference.cloned().unwrap_or_else(|| LanguageChoice::Tag { tag: current_language() });
        if let LanguageChoice::Tag { tag } = &current
            && !values.contains(&current)
        {
            values.push(current.clone());
            choices.push(ui::Choice::new(tag.clone()));
        }
        let selected = values.iter().position(|v| v == &current).unwrap_or_default();
        ui::dropdown(t("ui-language"), choices, selected, s.theme(), move |i, w, cx| pick(&values[*i], w, cx)).into_any_element()
    }
}
