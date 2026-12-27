use super::*;

pub fn checkbox(label: impl Into<SharedString>, checked: bool, mixed: bool, state: ButtonState, t: &Theme) -> Outlined<base::Checkbox> {
    square(label.into(), checked, mixed, state, t, false)
}

pub(crate) fn batch_checkbox(label: String, checked: bool, mixed: bool, state: ButtonState, t: &Theme) -> Outlined<base::Checkbox> {
    square(label.into(), checked, mixed, state, t, true)
}

fn square(label: SharedString, checked: bool, mixed: bool, state: ButtonState, t: &Theme, batch: bool) -> Outlined<base::Checkbox> {
    let m = &t.metrics;
    let square = div()
        .debug_selector(|| "checkbox-mark".into())
        .flex()
        .items_center()
        .justify_center()
        .size(px(m.spacing[3]))
        .rounded(px(m.radius_mark))
        .when(checked || mixed, |e| {
            e.bg(t.color(if batch { StatusInfo } else { ButtonPrimary })).child(icon(
                if mixed { Glyph::Minus } else { Glyph::Check },
                px(m.spacing[2]),
                t.color(if batch { TextEmphasis } else { Background }),
            ))
        })
        .when(!checked && !mixed, |e| {
            e.bg(t.color(if batch { Control } else { Field }))
                .border(px(m.separator))
                .border_color(gpui_kit::Hsla { a: 0.22, ..t.color(Border) })
        });
    let check = base::Checkbox::new(label.clone())
        .accessibility_label(label.clone())
        .checked(checked)
        .indeterminate(mixed)
        .flex()
        .items_center()
        .justify_center()
        .size(px(m.h24))
        .rounded(px(m.radius_mark))
        .child(div().size(px(m.h24)).flex_none().flex().items_center().justify_center().child(square))
        .when(state == ButtonState::Disabled, |e| e.disabled(true).opacity(m.disabled_opacity));
    Outlined::new(check, label, base::Checkbox::track_focus, state, m.radius_mark, t).face(m.h24, m.spacing[3], m.spacing[3])
}

pub fn labeled_checkbox(label: impl Into<SharedString>, checked: bool, mixed: bool, state: ButtonState, t: &Theme) -> Outlined<base::Checkbox> {
    let label = label.into();
    let mut check = checkbox(label.clone(), checked, mixed, state, t);
    check.control = check
        .control
        .w_auto()
        .justify_start()
        .gap(px(t.metrics.spacing[1]))
        .text_size(px(t.metrics.body))
        .text_color(t.color(Text))
        .child(div().debug_selector(|| "checkbox-label".into()).child(label));
    check
}

impl Outlined<base::Checkbox> {
    pub(crate) fn description(mut self, text: String) -> Self {
        self.control = self.control.aria_description(text);
        self
    }

    pub(crate) fn alert(mut self, t: &Theme) -> Self {
        self.control = self.control.text_color(t.color(TextAlert));
        self
    }
}

pub(crate) fn row_checkbox(label: String, checked: bool, blocked: bool, content: gpui_kit::Div, t: &Theme) -> Outlined<base::Checkbox> {
    let mut check = checkbox(label, checked, false, ButtonState::Normal, t);
    check.control = check
        .control
        .disabled(blocked)
        .size_full()
        .justify_start()
        .gap(px(t.metrics.spacing[1]))
        .child(content);
    check
}

pub(crate) fn detail_checkbox(label: String, detail: String, checked: bool, state: ButtonState, t: &Theme) -> Outlined<base::Checkbox> {
    let m = &t.metrics;
    let mut check = checkbox(label.clone(), checked, false, state, t);
    check.control = check
        .control
        .w_full()
        .h(px(m.h44))
        .justify_start()
        .gap(px(m.spacing[1]))
        .line_height(gpui_kit::relative(ROW_LINE))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .child(div().text_size(px(m.body)).text_color(t.color(Text)).truncate().child(label))
                .child(div().text_size(px(m.caption)).text_color(t.color(TextTertiary)).truncate().child(detail)),
        );
    check
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;

    #[gpui_kit::test]
    fn a_wide_labeled_checkbox_starts_at_the_left(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let check = labeled_checkbox("On", true, false, ButtonState::Normal, &s.theme);
            div().child(div().w(px(300.)).debug_selector(|| "column".into()).child(check))
        });
        let [column, mark, label] = ["column", "checkbox-mark", "checkbox-label"].map(|id| cx.debug_bounds(id).unwrap());
        let m = s.read_with(cx, |s, _| s.theme.metrics.clone());
        assert_eq!(mark.left(), column.left() + px((m.h24 - m.spacing[3]) / 2.));
        assert_eq!(label.left(), column.left() + px(m.h24 + m.spacing[1]));
    }
}
