//! A text box of several rows. It is as high as its rows, scrolls beyond them and starts at the first. The padding leaves
//! room for the wider border of the focus, which would cut the last row.
//! `leave_on_tab` drops the indent bindings of the textareas under a key context, which leaves Tab and Shift-Tab to the
//! focus navigation of the root. The shell calls it once for each context.
//! The wrapper registers as a gpui-base control root, so keyboard focus reveals the whole box.
use super::*;
use base::{
    A11yDisabledExt as _,
    input::{IndentInline, InputAccessibility, InputEditorStyle, OutdentInline, Textarea, TextareaState},
};
use gpui_kit::{Action as _, Focusable as _, KeyBinding, Unbind};

pub(crate) fn leave_on_tab(context: &str, cx: &mut App) {
    cx.bind_keys(
        [("tab", IndentInline.name()), ("shift-tab", OutdentInline.name())].map(|(key, action)| KeyBinding::new(key, Unbind(action.into()), Some(context))),
    )
}

pub fn text_area_state(label: impl Into<SharedString>, rows: usize, w: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    let label = label.into();
    cx.new(|cx| {
        let mut state = TextareaState::new(w, cx).rows(rows);
        state.set_accessibility(InputAccessibility::new(Some(gpui_kit::Role::TextInput)).with_label(Some(label)));
        state
    })
}

#[derive(IntoElement)]
pub struct TextArea {
    surface: gpui_kit::Div,
    input: Entity<TextareaState>,
    line: Option<f32>,
    style: InputEditorStyle,
}

pub fn text_area(input: &Entity<TextareaState>, rows: usize, mono: bool, invalid: bool, t: &Theme) -> TextArea {
    let m = &t.metrics;
    TextArea {
        surface: input_surface(t, invalid, false)
            .h(px(m.h20 * rows as f32 + 2. * m.spacing[1]))
            .py(px(m.spacing[1] - m.accent_line))
            .line_height(px(m.h20))
            .key_context("TextArea")
            .when(mono, |e| e.font_family(t.terminal_family.clone())),
        input: input.clone(),
        line: (!invalid).then_some(m.accent_line),
        style: InputEditorStyle {
            foreground: t.color(Text),
            muted_foreground: t.color(TextTertiary),
            background: t.color(Field),
            selection: t.input_selection,
            caret: t.color(StatusInfo),
            ..Default::default()
        },
    }
}

impl RenderOnce for TextArea {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = self.input.focus_handle(cx);
        let accent = self.style.caret;
        self.input.update(cx, |state, _| state.set_editor_style(self.style));
        let input = self.input.clone();
        let claim = move |w: &mut Window, cx: &mut App| input.update(cx, |input, cx| input.focus(w, cx));
        composition_keys(self.surface.id(("text-area", self.input.entity_id())), &self.input)
            .when_some(self.line, |e, line| focus::focus_style(e, |s| s.border_color(accent).border(px(line))))
            .child(div().size_full().child(Textarea::new(&self.input)))
            .children(first_input(handle.clone(), self.input.read(cx).is_editable(), claim, cx))
            .track_control_focus(&handle)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::TextareaState;

    struct Area(Entity<TextareaState>);
    impl gpui_kit::Global for Area {}

    #[gpui_kit::test]
    fn rows_set_the_height_and_tab_leaves(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |s, cx| {
            let area = cx.try_global::<Area>().map(|area| text_area(&area.0, 6, true, false, &s.theme));
            let area = div().w_full().debug_selector(|| "area".into()).children(area);
            div().child(area).child(text_input(&s.input, &s.theme).build())
        });
        let input = cx.update(|w, cx| {
            leave_on_tab("TextArea > Input", cx);
            let input = text_area_state("Domains", 6, w, cx);
            cx.set_global(Area(input.clone()));
            input
        });
        view.update(cx, |_, cx| cx.notify());
        draw(cx);
        key(cx, "tab");
        cx.update(|w, cx| w.input("one\ntwo", cx));
        draw(cx);
        assert_eq!(cx.debug_bounds("area").unwrap().size.height, px(6. * 20. + 16.));
        key(cx, "tab");
        cx.update(|w, cx| {
            assert_eq!(w.find_by_label("Name").focused(), Some(true));
            assert_eq!(input_value(&input, cx), "one\ntwo");
        });
        key(cx, "shift-tab");
        cx.update(|w, _| assert_eq!(w.find_by_label("Domains").focused(), Some(true)));
    }
}
