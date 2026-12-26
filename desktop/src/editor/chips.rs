//! Mirrors RokanViews/Editor/ChipsField.swift. Leave composition and ordinary
//! Backspace to the input. Only an empty draft removes a chip.
use super::*;
impl Sheet {
    pub(super) fn tags(&self, submit: bool, w: &mut Window, cx: &mut App) {
        let value = self.value(Tags, cx);
        if value.is_empty() || (!submit && !value.contains(',')) {
            return;
        }
        let (complete, draft) = if submit { (value.as_str(), "") } else { value.rsplit_once(',').unwrap() };
        self.set(Tags, draft, w, cx);
        let mut tags = self.editor.state().tags;
        let old = tags.len();
        tags.extend(editor_tags(complete.into()));
        if tags.len() != old {
            self.editor.set_tags(tags)
        }
    }
    fn remove_tag(&mut self, n: usize, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let mut tags = self.editor.state().tags;
        tags.remove(n);
        self.editor.set_tags(tags);
        self.changed(cx)
    }
}
impl simple::Form<'_, '_> {
    pub(super) fn chips(&self) -> Div {
        let theme = self.theme;
        let m = &theme.metrics;
        let chips = div()
            .flex()
            .flex_wrap()
            .gap(px(m.spacing[1]))
            .children(self.row.tags.iter().enumerate().map(|(n, name)| {
                ui::control(("editor-tag", n), arg("ui-remove-named", "name", name.clone()), theme)
                    .child(ui::tag(name.clone(), theme).child(icon(Glyph::X, px(m.icon_small), theme.color(Icon))))
                    .on_click(self.cx.listener(move |s, _, _, cx| s.remove_tag(n, cx)))
            }));
        let input = div()
            .flex_1()
            .min_w(px(m.h56 * 2.))
            .capture_key_down(self.cx.listener(|s, e: &gpui_kit::KeyDownEvent, _, cx| {
                let input = &s.fields[Tags as usize];
                if !input.read(cx).is_composing()
                    && ui::input_value(input, cx).is_empty()
                    && e.keystroke.key == "backspace"
                    && let Some(n) = s.editor.state().tags.len().checked_sub(1)
                {
                    cx.stop_propagation();
                    s.remove_tag(n, cx)
                }
            }))
            .child(ui::text_input(&self.sheet.fields[Tags as usize], theme).build());
        self.label("ui-editor-tags", chips.child(input)).children(self.error(Field::Tags))
    }
}
