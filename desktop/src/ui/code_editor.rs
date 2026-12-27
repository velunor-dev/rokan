//! Mirrors ConfigEditor and SiteText in SiteSheets.swift. The number column ends at
//! the h44 inset, followed by the text inset. Folding reserves an extra column.
//! SiteText adds the native 5 pt text container padding inside the 8 pt frame.
//! Its placeholder has a second 8 pt inset and uses the body font size. Tab leaves it as it leaves a `TextArea`.
//! The root binds focus as a gpui-base control root, so keyboard focus reveals the whole editor.
//! Editors expose the multi-line text role, which tells them apart from single-line fields.
//! A reader is read-only, not disabled: a disabled gpui-base editor takes no focus, so its text could not be selected.
//! A document looks like the terminal and leaves the search keys to its window. A part of a large file starts at a line
//! that may still be unknown, so its numbers stay blank until then, in a column as wide as they can get.
use super::*;
use base::input::{Editor, EditorLineNumberRenderer, EditorState, InputAccessibility, InputEditorStyle, LineDecoration};
use gpui_kit::{Focusable as _, Hsla, Pixels, ShapedLine, TextStyle, base::A11yDisabledExt as _};
use rokan_term::palette::Palette;
pub fn state(label: impl Into<SharedString>, value: impl Into<SharedString>, read_only: bool, w: &mut Window, cx: &mut App) -> Entity<EditorState> {
    editor_state(label.into(), value.into(), true, read_only, w, cx)
}

pub fn site_text_state(label: impl Into<SharedString>, value: impl Into<SharedString>, w: &mut Window, cx: &mut App) -> Entity<EditorState> {
    editor_state(label.into(), value.into(), false, false, w, cx)
}

pub fn reader_state(label: impl Into<SharedString>, value: impl Into<SharedString>, w: &mut Window, cx: &mut App) -> Entity<EditorState> {
    let state = editor_state(label.into(), value.into(), true, false, w, cx);
    state.update(cx, |s, cx| {
        s.set_soft_wrap(true, w, cx);
        s.set_readonly(true, cx)
    });
    state
}

pub fn document_state(label: impl Into<SharedString>, w: &mut Window, cx: &mut App) -> Entity<EditorState> {
    let state = editor_state(label.into(), "".into(), true, false, w, cx);
    state.update(cx, |s, cx| {
        s.set_auto_close(false, w, cx);
        s.set_soft_wrap(true, w, cx);
        s.set_searchable(false, cx)
    });
    state
}

fn editor_state(label: SharedString, value: SharedString, config: bool, read_only: bool, w: &mut Window, cx: &mut App) -> Entity<EditorState> {
    cx.new(|cx| {
        let mut s = EditorState::new(w, cx)
            .line_number(config)
            .folding(false)
            .indent_guides(false)
            .soft_wrap(!config)
            .default_value(value);
        s.set_accessibility(InputAccessibility::new(Some(gpui_kit::Role::MultilineTextInput)).with_label(Some(label)));
        s.set_disabled(read_only, cx);
        s
    })
}

pub fn marked_line(row: usize, t: &Theme) -> LineDecoration {
    LineDecoration::new(row).with_background(t.color(StatusAlert).opacity(0.14))
}

pub(super) fn site_text_surface(height: f32, invalid: bool, placeholder: bool, t: &Theme) -> gpui_kit::Div {
    let m = &t.metrics;
    let border = if invalid { m.accent_line } else { 0. };
    div()
        .flex_none()
        .h(px(height + 2. * m.spacing[1]))
        .py(px(m.spacing[1] - border))
        .px(px(m.spacing[1] + 5. * m.scale - border))
        .when(placeholder, |e| e.pl(px(m.spacing[3] - border)))
        .bg(t.color(Field))
        .rounded(px(m.radius))
        .when(invalid, |e| e.border(px(border)).border_color(t.color(StatusWarn)))
        .overflow_hidden()
}

pub fn site_text(input: &Entity<EditorState>, height: f32, invalid: bool, size: ControlSize, t: &Theme, cx: &App) -> gpui_kit::Div {
    let placeholder = size == ControlSize::Compact && input.read(cx).text().len() == 0;
    site_text_surface(height, invalid, placeholder, t)
        .key_context("TextArea")
        .child(code_editor(input, t).when(size == ControlSize::Compact && !placeholder, |e| e.text_size(px(t.metrics.caption))))
}

struct Gutter {
    size: Pixels,
    color: Hsla,
    gap: Pixels,
    width: Pixels,
    above: Option<u64>,
    digits: usize,
}

impl EditorLineNumberRenderer for Gutter {
    fn measure_line_numbers(&self, digits: usize, style: &TextStyle, w: &Window) -> (Pixels, Pixels) {
        if digits == 0 {
            return (px(0.), px(0.));
        }
        let font = w.text_system().resolve_font(&style.font());
        let width = w.text_system().layout_width(font, self.size, '0') * digits.max(self.digits);
        (width.max(self.width), self.gap)
    }

    fn shape_line_number(&self, number: usize, _: bool, style: &TextStyle, w: &Window, cx: &App) -> ShapedLine {
        let mut style = style.clone();
        style.font_size = self.size.into();
        style.color = self.color;
        match self.above {
            Some(above) => ().shape_line_number(number + above as usize, false, &style, w, cx),
            None => w.text_system().shape_line("".into(), self.size, &[], None),
        }
    }
}

#[derive(IntoElement)]
pub struct CodeEditor(Entity<EditorState>, InputEditorStyle, gpui_kit::Div, Gutter);
pub fn code_editor(state: &Entity<EditorState>, t: &Theme) -> CodeEditor {
    let style = InputEditorStyle {
        foreground: t.color(Text),
        muted_foreground: t.color(TextTertiary),
        background: t.color(Field),
        selection: t.input_selection,
        caret: t.color(StatusInfo),
        ..Default::default()
    };
    CodeEditor(
        state.clone(),
        style,
        div()
            .size_full()
            .overflow_hidden()
            .bg(t.color(Field))
            .font_family(t.terminal_family.clone())
            .text_size(px(t.metrics.body))
            .line_height(px(16. * t.metrics.scale))
            .text_color(t.color(Text)),
        Gutter {
            size: px(t.metrics.caption),
            color: t.tertiary_label,
            gap: px(6. * t.metrics.scale),
            width: px(t.metrics.h44),
            above: Some(0),
            digits: 0,
        },
    )
}
pub fn document_editor(state: &Entity<EditorState>, palette: &Palette, (above, digits): (Option<u64>, usize), t: &Theme) -> CodeEditor {
    let CodeEditor(state, style, surface, gutter) = code_editor(state, t);
    let [foreground, background] = [palette.foreground, palette.background].map(terminal_color);
    CodeEditor(
        state,
        InputEditorStyle {
            foreground,
            background,
            editor_active_line: Some(foreground.opacity(0.06)),
            ..style
        },
        surface
            .bg(background)
            .text_color(foreground)
            .text_size(px(t.terminal_size))
            .line_height(px((t.terminal_size * 1.5).round())),
        Gutter {
            gap: px(t.metrics.spacing[2]),
            above,
            digits,
            ..gutter
        },
    )
}
pub fn terminal_color(color: rokan_term::vte::ansi::Rgb) -> Hsla {
    gpui_kit::rgb(u32::from_be_bytes([0, color.r, color.g, color.b])).into()
}
impl Styled for CodeEditor {
    fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
        self.2.style()
    }
}
impl RenderOnce for CodeEditor {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.0.update(cx, |s, _| s.set_editor_style(self.1));
        let editor = self.0.clone();
        let focus = editor.focus_handle(cx);
        let editable = editor.read(cx).is_editable();
        self.2
            .id(("code-editor", self.0.entity_id()))
            .map(|e| composition_keys(e, &self.0))
            .child(Editor::new(&self.0).with_line_number_renderer(self.3))
            .children(first_input(focus.clone(), editable, move |w, cx| editor.update(cx, |e, cx| e.focus(w, cx)), cx))
            .track_control_focus(&focus)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::EditorState;

    struct Reader(Entity<EditorState>, Entity<Fixture>);
    impl Render for Reader {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let t = &self.1.read(cx).theme;
            let close = button("Close", ButtonKind::Secondary, ControlSize::Regular).id("close").build(t);
            div().child(div().w(px(300.)).h(px(200.)).child(code_editor(&self.0, t))).child(close)
        }
    }

    fn reader(cx: &mut TestAppContext, f: Entity<Fixture>, text: String) -> (Entity<EditorState>, &mut VisualTestContext) {
        let mut state = None;
        let (_, cx) = cx.add_window_view(|w, cx| {
            let editor = code_editor::reader_state("server.js", text, w, cx);
            state = Some(editor.clone());
            let view = cx.new(|_| Reader(editor, f));
            base::Root::new(view, w, cx)
        });
        cx.update(|w, _| w.activate_window());
        draw(cx);
        (state.unwrap(), cx)
    }

    #[gpui_kit::test]
    fn numbered_text_knows_its_lines(cx: &mut TestAppContext) {
        let (f, cx) = fixture(cx, 100, |_, _| div());
        let many = "x\n".repeat(19_999) + "x";
        for (text, lines) in [("", 1), ("one\ntwo", 2), ("one\ntwo\n", 3), ("one\r\ntwo\r\n", 3), (many.as_str(), 20_000)] {
            let (state, cx) = reader(cx, f.clone(), text.to_owned());
            state.read_with(cx, |s, _| {
                assert_eq!(base::input::RopeExt::lines_len(s.text()), lines);
                assert!(!s.is_editable());
                assert!(s.text_origin_offset().unwrap() >= px(50.));
            });
        }
        let long = "word ".repeat(200);
        let (state, cx) = reader(cx, f, long.clone());
        let rows = state.read_with(cx, |s, _| [0..1, 100..101].map(|r| s.range_to_bounds(&r).unwrap().top()));
        assert!(rows[1] > rows[0], "a long line wraps: {rows:?}");
        let at = cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::MultilineTextInput)[0].bounds().center());
        cx.simulate_click(at, gpui_kit::Modifiers::none());
        draw(cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-a cmd-c" } else { "ctrl-a ctrl-c" });
        assert_eq!(cx.update(|_, cx| cx.read_from_clipboard()).and_then(|c| c.text()), Some(long));
        key(cx, "tab");
        cx.update(|w, _| assert_eq!(w.find("close").focused(), Some(true), "Tab leaves the reader"));
    }
}
