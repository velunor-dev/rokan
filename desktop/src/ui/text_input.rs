//! Fields claim their dialog's first-input slot (ui::dialog) while painted, so dialogs need no focus code.
//! The field root binds focus as a gpui-base control root, so keyboard focus reveals the whole field.
//! GPUI masks with U+2022. At the h24 size Arial gives a 6 px dot and an 8 px
//! advance without changing the underlying input, caret mapping or accessibility.
//! Enter and Esc in a field go through on_enter and TextInput::on_escape. The platforms give the key that ends a
//! composition to the IME (macOS sends keys to the input context first and swallows the Enter that ends a composition;
//! Windows reports VK_PROCESSKEY), but gpui-base 1.1 still emits PressEnter for an Enter that reaches a composing input,
//! and its Escape commits the composition and then propagates, so a dialog's Cancel or an outer key listener (global
//! search, the batch bar) would act on it. composition_keys takes both actions in their capture phase while the input is
//! composing, commits the text as typed and stops the key there, as the IMEs do; the shared field, the code editor, the
//! quick-command textarea and the terminal command bar use it, and every single-line field renders through FieldView
//! (check.sh keeps base::Input::new here and PressEnter matching inside ui). on_enter also skips a composing PressEnter,
//! for inputs rendered elsewhere.
//! `trailing` puts a button that opens a list or a calendar at the end of the field, and `compact` fits it into a table row.
//! A field that loses focus mid-composition keeps the text as typed (gpui-base); on Windows os::ime ends the composition.
//! Command bars (terminal, batch) edit a textarea through command_input and command_field: single-line inputs silently
//! strip line breaks and tabs, so a multi-line command would run changed. It shows up to COMMAND_ROWS lines, as many as
//! the confirmation of the Mac batch bar, and scrolls beyond that. A bar adds command_growth to its own height. The
//! field is a CommandBar key context, where the shell unbinds the textarea's Enter, Shift-Enter and Esc, so Enter and
//! Shift-Enter that do not end a composition submit (Up and Down only in the terminal's bar, which recalls history),
//! and binds Alt-Enter to the textarea's line break: the native CommandField is an NSTextField, whose Return and
//! Shift-Return send insertNewline: and Option-Return insertNewlineIgnoringFieldEditor:. Cmd-Enter (Ctrl-Enter on
//! Windows) keeps the textarea's binding. Those unbound keys skip the actions composition_keys captures, so the field
//! ends a composition on a raw Enter or Esc itself and stops the key before a bar or the dock acts on it. Tab and
//! Shift-Tab move focus as in the Mac text field: the shell drops the textarea's indent bindings there, leaving the
//! root's focus navigation.
//! `CommandField::framed` is the same field in a form, for pasted text that must keep its line breaks.
//! TextInput::reveal adds «Show» / «Hide» to a masked field. Neither state gives the value to assistive technology. The
//! mask comes back when the field is no longer drawn (its form closed or the app locked), which also clears what was
//! copied from the shown text: that copy goes through clipboard::copy_sensitive, as gpui-base would write it to the plain
//! clipboard. A click on the button leaves the focus and the caret where they were.
use super::*;
use base::input::{
    Copy, Cut, Enter, Escape, InputAccessibility, InputBaseState, InputEditorStyle, InputEvent, InputModeKind, InputState, RopeExt as _, Textarea,
    TextareaState,
};
use gpui_kit::{BoxShadow, EntityInputHandler as _, Focusable as _, base::A11yDisabledExt as _};

fn end_composition<M: InputModeKind>(input: &Entity<InputBaseState<M>>, w: &mut Window, cx: &mut App) {
    if input.read(cx).is_composing() {
        input.update(cx, |i, cx| i.unmark_text(w, cx));
        cx.stop_propagation()
    }
}
pub(crate) fn composition_keys<E: InteractiveElement, M: InputModeKind>(e: E, input: &Entity<InputBaseState<M>>) -> E {
    let end = end_composition::<M>;
    let (enter, escape) = (input.clone(), input.clone());
    e.capture_action(move |_: &Enter, w, cx| end(&enter, w, cx))
        .capture_action(move |_: &Escape, w, cx| end(&escape, w, cx))
}

pub(crate) fn mask_dots(field: gpui_kit::Div, theme: &Theme) -> gpui_kit::Div {
    dots(field, px(theme.metrics.h24))
}
fn dots(field: gpui_kit::Div, size: gpui_kit::Pixels) -> gpui_kit::Div {
    field.font_family("Arial").text_size(size).line_height(size)
}

pub fn input_state(label: impl Into<SharedString>, placeholder: impl Into<SharedString>, masked: bool, w: &mut Window, cx: &mut App) -> Entity<InputState> {
    let label = label.into();
    cx.new(|cx| {
        let mut state = InputState::new(w, cx).placeholder(placeholder).masked(masked);
        state.set_accessibility(
            InputAccessibility::new(Some(gpui_kit::Role::TextInput))
                .with_label(Some(label))
                .with_value_exposed(!masked),
        );
        state
    })
}

const COMMAND_ROWS: usize = 4;

/// A filter field on `source`: `write` gets what is typed, and `read` fills it, neither during an IME composition.
pub fn query_input<V: 'static, S: 'static>(
    label: String,
    source: &Entity<S>,
    read: fn(&S) -> &str,
    write: fn(&Entity<S>, String, &mut App),
    w: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let input = input_state(label.clone(), label, false, w, cx);
    fill_input(&input, read(source.read(cx)).to_owned(), w, cx);
    let (owner, mut last) = (source.clone(), input_value(&input, cx));
    cx.observe(&input, move |_, input, cx| {
        let typed = input_value(&input, cx);
        if !input.read(cx).is_composing() && typed != last {
            write(&owner, typed.to_string(), cx);
            last = typed
        }
    })
    .detach();
    let field = input.downgrade();
    cx.observe_in(source, w, move |_, source, w, cx| {
        let query = read(source.read(cx));
        if let Some(input) = field.upgrade()
            && !input.read(cx).is_composing()
            && input_value(&input, cx).as_ref() != query
        {
            let query = query.to_owned();
            fill_input(&input, query, w, cx)
        }
        cx.notify()
    })
    .detach();
    input
}

pub fn command_input(label: impl Into<SharedString>, w: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    let label = label.into();
    cx.new(|cx| {
        let mut state = TextareaState::new(w, cx).placeholder(label.clone()).soft_wrap(false).auto_grow(1, COMMAND_ROWS);
        state.set_accessibility(InputAccessibility::new(Some(gpui_kit::Role::TextInput)).with_label(Some(label)));
        state
    })
}

pub fn command_growth(input: &Entity<TextareaState>, t: &Theme, cx: &App) -> f32 {
    (input.read(cx).text().lines_len().clamp(1, COMMAND_ROWS) - 1) as f32 * t.metrics.h20
}

#[derive(IntoElement)]
pub struct CommandField {
    field: gpui_kit::Stateful<gpui_kit::Div>,
    input: Entity<TextareaState>,
    style: InputEditorStyle,
}
pub fn command_field(
    id: impl Into<ElementId>,
    input: &Entity<TextareaState>,
    height: f32,
    t: &Theme,
    cx: &App,
    submit: impl Fn(&gpui_kit::KeyDownEvent, &mut Window, &mut App) + 'static,
) -> CommandField {
    let keys = input.clone();
    CommandField {
        field: composition_keys(input_area(id, &input.focus_handle(cx), t), input)
            .key_context("CommandBar")
            .min_w_0()
            .flex_1()
            .h(px(height + command_growth(input, t, cx)))
            .py(px((height - t.metrics.h20) / 2.))
            .line_height(px(t.metrics.h20))
            .rounded(px(t.metrics.radius))
            .bg(t.color(Panel))
            .font_family(t.terminal_family.clone())
            .overflow_hidden()
            .on_key_down(move |e, w, cx| match e.keystroke.key.as_str() {
                "enter" | "escape" if keys.read(cx).is_composing() => {
                    end_composition(&keys, w, cx);
                    w.prevent_default()
                }
                "enter" => {
                    if !e.is_held {
                        submit(e, w, cx)
                    }
                    w.prevent_default();
                    cx.stop_propagation()
                }
                _ => {}
            }),
        input: input.clone(),
        style: InputEditorStyle {
            foreground: t.color(Text),
            muted_foreground: t.color(TextTertiary),
            background: t.color(Panel),
            selection: t.input_selection,
            caret: t.color(ChartBlue),
            ..Default::default()
        },
    }
}
impl CommandField {
    pub(crate) fn framed(mut self, invalid: bool, t: &Theme) -> Self {
        self.field = self
            .field
            .w_full()
            .flex_none()
            .px(px(t.metrics.spacing[1]))
            .bg(t.color(Field))
            .border(px(if invalid { t.metrics.accent_line } else { t.metrics.separator }))
            .border_color(t.color(if invalid { StatusWarn } else { Separator }));
        self.style.background = t.color(Field);
        self
    }
}
impl RenderOnce for CommandField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.input.update(cx, |state, _| state.set_editor_style(self.style));
        self.field.child(Textarea::new(&self.input))
    }
}

pub fn on_commit<T: 'static>(
    input: &Entity<InputState>,
    w: &mut Window,
    cx: &mut Context<T>,
    commit: impl Fn(&mut T, SharedString, &mut Window, &mut Context<T>) + 'static,
) {
    let pending = std::rc::Rc::new(std::cell::Cell::new(false));
    let commit = std::rc::Rc::new(commit);
    let waiting = pending.clone();
    let finish = commit.clone();
    cx.observe_in(input, w, move |this, input, w, cx| {
        if waiting.get() && !input.read(cx).is_composing() {
            waiting.set(false);
            finish(this, input_value(&input, cx), w, cx);
        }
    })
    .detach();
    cx.subscribe_in(input, w, move |this, input, event: &InputEvent, w, cx| {
        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            pending.set(input.read(cx).is_composing());
            if !pending.get() {
                commit(this, input_value(input, cx), w, cx);
            }
        }
    })
    .detach();
}

pub fn on_enter<T: 'static>(
    input: &Entity<InputState>,
    w: &mut Window,
    cx: &mut Context<T>,
    enter: impl Fn(&mut T, &Entity<InputState>, Enter, &mut Window, &mut Context<T>) + 'static,
) {
    cx.subscribe_in(input, w, move |this, input, event: &InputEvent, w, cx| {
        if let &InputEvent::PressEnter { secondary, shift } = event
            && !input.read(cx).is_composing()
        {
            enter(this, input, Enter { secondary, shift }, w, cx)
        }
    })
    .detach();
}

pub struct TextInput<'a> {
    input: &'a Entity<InputState>,
    theme: &'a Theme,
    label: Option<SharedString>,
    error: Option<SharedString>,
    invalid: bool,
    icon: Option<Glyph>,
    mono: bool,
    large_mask: bool,
    reveal: Option<(ElementId, bool)>,
    focused: bool,
    escape: Option<Listener<Escape>>,
    holds_press: bool,
    trailing: Option<gpui_kit::AnyElement>,
    compact: bool,
}
pub fn sidebar_filter<'a>(input: &'a Entity<InputState>, theme: &'a Theme) -> TextInput<'a> {
    TextInput {
        icon: Some(Glyph::MagnifyingGlass),
        holds_press: true,
        ..text_input(input, theme)
    }
}
pub fn text_input<'a>(input: &'a Entity<InputState>, theme: &'a Theme) -> TextInput<'a> {
    TextInput {
        input,
        theme,
        label: None,
        error: None,
        invalid: false,
        icon: None,
        mono: false,
        large_mask: false,
        reveal: None,
        focused: false,
        escape: None,
        holds_press: false,
        trailing: None,
        compact: false,
    }
}
impl TextInput<'_> {
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = Some(error.into());
        self
    }
    pub(crate) fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }
    pub fn icon(mut self, icon: Glyph) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }
    pub(crate) fn large_mask(mut self) -> Self {
        self.large_mask = true;
        self
    }
    pub fn reveal(mut self, id: impl Into<ElementId>, cx: &App) -> Self {
        self.reveal = Some((id.into(), !self.input.read(cx).is_editable()));
        self
    }
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }
    pub fn on_escape(mut self, escape: impl Fn(&Escape, &mut Window, &mut App) + 'static) -> Self {
        self.escape = Some(std::rc::Rc::new(escape));
        self
    }
    pub(super) fn trailing(mut self, button: impl IntoElement) -> Self {
        self.trailing = Some(button.into_any_element());
        self
    }
    pub(super) fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
    fn field(&self, invalid: bool) -> FieldView {
        let t = self.theme;
        let m = &t.metrics;
        let field = input_surface(t, invalid, self.focused)
            .when(self.compact, |e| e.h(px(m.h24)).text_size(px(m.caption)))
            .when(self.mono, |e| e.font_family(t.terminal_family.clone()))
            .when_some(self.icon, |e, g| e.child(icon(g, px(m.icon_small), t.color(Icon))));
        self.editor(field, t.color(Field), (!invalid).then_some(m.accent_line))
    }

    fn editor(&self, field: gpui_kit::Div, background: gpui_kit::Hsla, focus_line: Option<f32>) -> FieldView {
        let t = self.theme;
        FieldView {
            field,
            input: self.input.clone(),
            focus_line,
            escape: self.escape.clone(),
            holds_press: self.holds_press,
            trailing: None,
            dots: self.large_mask.then_some(px(t.metrics.h24)),
            reveal: self.reveal.clone().map(|(id, disabled)| {
                ["ui-ai-secret-show", "ui-ai-secret-hide"].map(|title| {
                    let input = self.input.clone();
                    button(rokan_app::i18n::t(title), ButtonKind::Text, ControlSize::Compact)
                        .id(id.clone())
                        .disabled(disabled)
                        .on_click(move |_, w, cx| input.update(cx, |i, cx| i.toggle_masked(w, cx)))
                        .build(t)
                        .flex_none()
                        .mr(px(-t.metrics.spacing[0]))
                })
            }),
            style: InputEditorStyle {
                foreground: t.color(Text),
                muted_foreground: t.color(TextTertiary),
                background,
                selection: t.input_selection,
                caret: t.color(StatusInfo),
                ..Default::default()
            },
        }
    }

    pub(crate) fn compact_area(self, height: f32, cx: &App) -> impl IntoElement {
        let placeholder = self.input.read(cx).text().len() == 0;
        let field = code_editor::site_text_surface(height, false, placeholder, self.theme)
            .flex()
            .items_start()
            .font_family(self.theme.terminal_family.clone())
            .text_size(px(if placeholder { self.theme.metrics.body } else { self.theme.metrics.caption }));
        self.editor(field, self.theme.color(Field), None)
    }
    pub(crate) fn global_search(self) -> impl IntoElement {
        let m = &self.theme.metrics;
        let field = div()
            .flex()
            .items_center()
            .h(px(m.h48))
            .px(px(m.spacing[2]))
            .gap(px(m.spacing[2]))
            .text_size(px(m.search_input))
            .child(icon(Glyph::MagnifyingGlass, px(m.search_input), self.theme.color(TextTertiary)));
        self.editor(field, self.theme.color(PanelRaised), None)
    }

    pub(crate) fn filled(self) -> impl IntoElement {
        let mut field = self.field(false);
        field.focus_line = None;
        field.field = field.field.border_0().shadow(vec![]);
        field
    }

    pub(crate) fn caret_only(self) -> impl IntoElement {
        let mut field = self.field(false);
        field.focus_line = None;
        field
    }

    pub(crate) fn search_field(self, invalid: bool) -> impl IntoElement {
        let mut field = self.field(invalid);
        let m = &self.theme.metrics;
        field.field = field
            .field
            .h(px(m.h28))
            .border(px(m.separator))
            .when(invalid, |e| e.border_color(self.theme.color(StatusAlert)));
        field.style.caret = self.theme.color(ChartBlue);
        field.focus_line = (!invalid).then_some(m.separator);
        field
    }

    pub fn build(self) -> impl IntoElement {
        let t = self.theme;
        let input = self.input.entity_id();
        let m = &t.metrics;
        let mut field = self.field(self.invalid || self.error.is_some());
        field.trailing = self.trailing;
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(m.spacing[1]))
            .text_size(px(m.caption))
            .text_color(t.color(TextSecondary))
            .children(self.label)
            .child(field)
            .when_some(self.error, |e, err| {
                e.child(error_text_small(("field-error", input), err, t).debug_selector(|| "field-error".into()))
            })
    }
}

pub(crate) fn input_surface(t: &Theme, invalid: bool, focused: bool) -> gpui_kit::Div {
    input_look(div().flex().items_center().gap(px(t.metrics.spacing[1])).w_full(), t, invalid, focused)
}

pub(crate) fn input_look<E: Styled>(field: E, t: &Theme, invalid: bool, focused: bool) -> E {
    let m = &t.metrics;
    field
        .h(px(m.h32))
        .px(px(m.spacing[1]))
        .rounded(px(m.radius))
        .bg(t.color(Field))
        .text_size(px(m.body))
        .text_color(t.color(Text))
        .shadow(vec![
            BoxShadow::new(px(0.), px(m.separator), t.color(Terminal).opacity(0.2))
                .blur_radius(px(m.radius_bar))
                .inset(),
        ])
        .border(px(if invalid || focused { m.accent_line } else { m.separator }))
        .border_color(t.color(if invalid {
            StatusWarn
        } else if focused {
            StatusInfo
        } else {
            Separator
        }))
}

#[derive(IntoElement)]
struct FieldView {
    field: gpui_kit::Div,
    input: Entity<InputState>,
    focus_line: Option<f32>,
    escape: Option<Listener<Escape>>,
    holds_press: bool,
    dots: Option<gpui_kit::Pixels>,
    trailing: Option<gpui_kit::AnyElement>,
    reveal: Option<[ButtonFace; 2]>,
    style: InputEditorStyle,
}
#[derive(Default)]
struct Revealed(Option<clipboard::SensitiveCopy>);

fn revealed(input: &Entity<InputState>, w: &mut Window, cx: &mut App) -> Entity<Revealed> {
    w.use_keyed_state(("revealed", input.entity_id()), cx, |w, cx| {
        let secret = input.clone();
        cx.observe_window_activation(w, move |_, w, cx| {
            if !w.is_window_active() {
                secret.update(cx, |i, cx| i.set_masked(true, w, cx));
            }
        })
        .detach();
        let input = input.clone();
        cx.on_release_in(w, move |state: &mut Revealed, w, cx| {
            input.update(cx, |i, cx| i.set_masked(true, w, cx));
            if let Some(copy) = state.0.take() {
                copy.clear(cx)
            }
        })
        .detach();
        Revealed::default()
    })
}
fn copy_revealed(state: &Entity<Revealed>, input: &Entity<InputState>, cut: bool, w: &mut Window, cx: &mut App) {
    let text = input.read(cx).selected_value();
    if input.read(cx).presentation().is_masked() || text.is_empty() {
        return;
    }
    cx.stop_propagation();
    if let Some(copy) = state.update(cx, |s, _| s.0.take()) {
        copy.clear(cx)
    }
    match clipboard::copy_sensitive(text.into(), cx) {
        Ok(copy) => {
            state.update(cx, |s, _| s.0 = Some(copy));
            if cut && input.read(cx).is_editable() {
                input.update(cx, |i, cx| i.replace("", w, cx))
            }
        }
        Err(_) => toast::copied(false, cx),
    }
}
impl RenderOnce for FieldView {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.input.focus_handle(cx);
        let input = self.input.clone();
        let editable = input.read(cx).is_editable();
        let accent = self.style.caret;
        let masked = input.read(cx).presentation().is_masked();
        let reveal = self.reveal.map(|[show, hide]| (revealed(&input, w, cx), if masked { show } else { hide }));
        let copies = reveal.as_ref().map(|(state, _)| (state.clone(), input.clone()));
        self.input.update(cx, |state, _| state.set_editor_style(self.style));
        self.field
            .when_some(self.dots.filter(|_| masked && !input_is_empty(&input, cx)), dots)
            .id(("field", self.input.entity_id()))
            .when_some(self.focus_line, |e, line| focus::focus_style(e, |s| s.border_color(accent).border(px(line))))
            .map(|e| composition_keys(e, &self.input))
            .when_some(self.escape, |e, escape| e.capture_action(move |a: &Escape, w, cx| escape(a, w, cx)))
            .when_some(copies, |e, (state, input)| {
                let (cut_state, cut_input) = (state.clone(), input.clone());
                e.capture_action(move |_: &Copy, w, cx| copy_revealed(&state, &input, false, w, cx))
                    .capture_action(move |_: &Cut, w, cx| copy_revealed(&cut_state, &cut_input, true, w, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // A drag that starts in the text selects it, and does not move the panel around it.
                    .when(self.holds_press, |e| {
                        e.on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    })
                    .child(base::Input::new(&self.input)),
            )
            .children(reveal.map(|(_, button)| div().flex_none().capture_any_mouse_down(|_, w, _| w.prevent_default()).child(button)))
            .children(
                self.trailing
                    .map(|button| div().flex_none().capture_any_mouse_down(|_, w, _| w.prevent_default()).child(button)),
            )
            .children(first_input(
                focus.clone(),
                editable,
                move |w, cx| {
                    input.update(cx, |i, cx| {
                        i.focus(w, cx);
                        i.select_all(w, cx)
                    })
                },
                cx,
            ))
            .track_control_focus(&focus)
    }
}

pub fn input_area(id: impl Into<ElementId>, focus: &gpui_kit::FocusHandle, t: &Theme) -> gpui_kit::Stateful<gpui_kit::Div> {
    focus_ring(div().id(id).track_focus(focus), t)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::InputEvent;
    use gpui_kit::{ElementInputHandler, test::TestInput};

    #[gpui_kit::test]
    fn gpui_base_hands_enter_and_escape_to_a_composing_field(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |s, cx| {
            div()
                .on_key_down(cx.listener(|s: &mut Fixture, e: &gpui_kit::KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        s.events.push(s.input.read(cx).is_composing() as usize)
                    }
                }))
                .child(base::Input::new(&s.input))
        });
        let input = view.read_with(cx, |s, _| s.input.clone());
        view.update_in(cx, |_, w, cx| {
            cx.subscribe_in(&input, w, |s, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    s.events.push(10 + input.read(cx).is_composing() as usize)
                }
            })
            .detach()
        });
        key(cx, "tab");
        compose(cx, &input, "zhong");
        key(cx, "enter");
        key(cx, "escape");
        view.read_with(cx, |s, cx| {
            assert_eq!(s.events, [11, 0]);
            assert_eq!(input_value(&input, cx), "zhong");
        });
    }

    #[gpui_kit::test]
    fn enter_and_escape_end_a_composition_before_they_reply(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |s, cx| {
            div().child(
                text_input(&s.input, &s.theme)
                    .on_escape(cx.listener(|s: &mut Fixture, _, _, _| s.events.push(0)))
                    .build(),
            )
        });
        let input = view.read_with(cx, |s, _| s.input.clone());
        view.update_in(cx, |_, w, cx| on_enter(&input, w, cx, |s, _, _, _, _| s.events.push(1)));
        key(cx, "tab");
        for (text, end, value) in [("zhong", "escape", "zhong"), ("guo", "enter", "zhongguo")] {
            compose(cx, &input, text);
            key(cx, end);
            view.read_with(cx, |s, cx| {
                assert!(s.events.is_empty(), "{end}");
                assert!(!input.read(cx).is_composing(), "{end}");
                assert_eq!(input_value(&input, cx), value);
            });
        }
        key(cx, "enter");
        key(cx, "escape");
        view.read_with(cx, |s, _| assert_eq!(s.events, [1, 0]));
    }

    #[gpui_kit::test]
    fn a_filter_and_its_source_wait_for_the_end_of_a_composition(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |s, _| div().children(s.next.as_ref().map(|input| text_input(input, &s.theme).build())));
        let source = cx.update(|_, cx| cx.new(|_| vec!["old".to_owned()]));
        let input = view.update_in(cx, |s, w, cx| {
            let write = |source: &Entity<Vec<String>>, text, cx: &mut App| source.update(cx, |s, _| s.push(text));
            let input = query_input("Name".into(), &source, |s| s.last().unwrap(), write, w, cx);
            s.next = Some(input.clone());
            cx.notify();
            input
        });
        let change = |text: &str, cx: &mut VisualTestContext| {
            source.update(cx, |s, cx| {
                s.push(text.into());
                cx.notify()
            });
            draw(cx)
        };
        draw(cx);
        view.read_with(cx, |_, cx| assert_eq!(input_value(&input, cx), "old"));
        key(cx, "tab");
        compose(cx, &input, "zhong");
        change("new", cx);
        source.read_with(cx, |s, _| assert_eq!(*s, ["old", "new"]));
        key(cx, "enter");
        let typed = view.read_with(cx, |_, cx| input_value(&input, cx));
        assert!(typed.contains("zhong"), "{typed}");
        source.read_with(cx, |s, _| assert_eq!(s.last().unwrap(), typed.as_ref()));
        change("cleared", cx);
        view.read_with(cx, |_, cx| assert_eq!(input_value(&input, cx), "cleared"));
    }

    #[gpui_kit::test]
    fn blur_commits_the_composition_as_typed(cx: &mut TestAppContext) {
        let (view, cx) = fixture(cx, 100, |s, _| {
            div()
                .child(text_input(&s.input, &s.theme).build())
                .children(s.next.as_ref().map(|input| text_input(input, &s.theme).build()))
        });
        let input = view.read_with(cx, |s, _| s.input.clone());
        view.update_in(cx, |s, w, cx| {
            s.next = Some(input_state("Next", "", false, w, cx));
            cx.notify();
        });
        draw(cx);
        key(cx, "tab");
        cx.update(|w, cx| {
            fill_input(&input, "aXXb", w, cx);
            input.update(cx, |state, cx| state.set_selected_range(1..3, cx));
            let mut handler = TestInput::new(ElementInputHandler::new(w.find_by_label("Name").bounds(), input.clone()), w);
            handler.compose_text(None, "zhong", None, cx);
            w.focus_next(cx);
        });
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find_by_label("Next").focused(), Some(true)));
        view.read_with(cx, |s, cx| {
            assert!(!input.read(cx).is_composing());
            assert_eq!(input_value(&input, cx), "azhongb");
            assert_eq!(s.submitted, "azhongb");
        });
    }

    #[gpui_kit::test]
    fn reveal_keeps_text_and_is_not_spoken(cx: &mut TestAppContext) {
        use gpui_kit::Focusable;
        let (view, cx) = fixture(cx, 100, |s, cx| {
            div().children(
                s.next
                    .as_ref()
                    .map(|input| text_input(input, &s.theme).label("Password").large_mask().reveal("reveal", cx).build()),
            )
        });
        let secret = "correct horse";
        let input = view.update_in(cx, |s, w, cx| {
            let input = input_state("Password", "", true, w, cx);
            fill_input(&input, secret, w, cx);
            input.update(cx, |i, cx| {
                i.focus(w, cx);
                i.set_selected_range(3..3, cx)
            });
            s.next = Some(input.clone());
            cx.notify();
            input
        });
        cx.simulate_accessibility_activation();
        draw(cx);
        let state = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                assert!(!w.debug_a11y_tree_json().unwrap().contains("horse"));
                let button = w.find("reveal");
                let title = [("ui-ai-secret-show", true), ("ui-ai-secret-hide", false)]
                    .into_iter()
                    .find(|(key, _)| button.label() == Some(rokan_app::i18n::t(key).as_str()));
                let masked = input.read(cx).presentation().is_masked();
                assert_eq!(title.map(|t| t.1), Some(masked), "the button names what it does");
                (masked, input.focus_handle(cx).is_focused(w), input.read(cx).selected_range())
            })
        };
        let press = |cx: &mut VisualTestContext| {
            let at = cx.update(|w, _| w.find("reveal").bounds().center());
            cx.simulate_click(at, gpui_kit::Modifiers::none());
            draw(cx)
        };
        let copy = |cx: &mut VisualTestContext| {
            let mac = cfg!(target_os = "macos");
            cx.simulate_keystrokes(if mac { "cmd-a cmd-c" } else { "ctrl-a ctrl-c" });
            draw(cx);
            cx.update(|_, cx| cx.read_from_clipboard()).and_then(|c| c.text())
        };
        assert_eq!(state(cx), (true, true, 3..3));
        press(cx);
        assert_eq!(state(cx), (false, true, 3..3));
        press(cx);
        assert_eq!(state(cx), (true, true, 3..3));
        assert_eq!(copy(cx), None, "a masked value is not copied");
        key(cx, "tab");
        key(cx, "space");
        assert_eq!(state(cx), (false, false, 0..secret.len()));
        cx.update(|w, _| assert_eq!(w.find("reveal").focused(), Some(true), "the keyboard stays on the button"));
        key(cx, "shift-tab");
        assert_eq!(copy(cx).as_deref(), Some(secret));
        cx.update(|_, cx| assert_eq!(*input_secret(&input, cx), secret));
        view.update(cx, |s, cx| {
            s.next = None;
            cx.notify()
        });
        draw(cx);
        draw(cx);
        cx.update(|_, cx| {
            assert!(input.read(cx).presentation().is_masked(), "hidden again once the form is gone");
            assert!(cx.read_from_clipboard().and_then(|c| c.text()).is_none_or(|t| t.is_empty()));
        });
    }

    #[gpui_kit::test]
    fn text_input_edits_and_composes(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| div().child(text_input(&s.input, &s.theme).build()));
        key(cx, "tab");
        cx.update(|w, cx| w.input("ab", cx));
        key(cx, "backspace");
        cx.update(|w, cx| {
            let input = s.read(cx).input.clone();
            assert_eq!(input_value(&input, cx), "a");
            let bounds = w.find_by_label("Name").bounds();
            let mut handler = TestInput::new(ElementInputHandler::new(bounds, input), w);
            handler.compose_text(None, "zhong", Some(5..5), cx);
            assert_eq!(handler.marked_text_range(cx), Some(1..6));
            handler.commit_text("中", cx);
            assert_eq!(handler.marked_text_range(cx), None);
        });
        key(cx, "enter");
        s.read_with(cx, |s, cx| {
            assert_eq!(text_input(&s.input, &s.theme).field(false).style.selection, gpui_kit::rgb(0x3b5d82).into());
            assert_eq!(input_value(&s.input, cx), "a中");
            assert_eq!(s.submitted, "a中");
        });
    }
}
