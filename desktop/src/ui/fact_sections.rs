//! Facts under headings, a column of labels and a column of values: what a plugin does to a server, what a forward changes
//! on either host. A value wraps. What is said about it follows it, or stands below it in small type. A label that repeats
//! the one above it is not drawn, as for the ports that a host opens.
use super::*;
use gpui_kit::Div;

pub struct Fact {
    label: SharedString,
    value: SharedString,
    note: Option<SharedString>,
    below: Option<SharedString>,
    status: Option<Status>,
    mono: bool,
    warn: bool,
    action: Option<gpui_kit::AnyElement>,
}
pub fn fact(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Fact {
    Fact {
        label: label.into(),
        value: value.into(),
        note: None,
        below: None,
        status: None,
        mono: false,
        warn: false,
        action: None,
    }
}
impl Fact {
    pub fn note(mut self, text: Option<String>) -> Self {
        self.note = text.map(Into::into);
        self
    }
    pub fn below(mut self, text: Option<String>) -> Self {
        self.below = text.map(Into::into);
        self
    }
    pub(crate) fn status(mut self, status: Option<Status>) -> Self {
        self.status = status;
        self
    }
    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }
    pub fn warn(mut self, warn: bool) -> Self {
        self.warn = warn;
        self
    }
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

pub fn fact_heading(title: impl Into<SharedString>, t: &Theme) -> Div {
    div().font_weight(SEMIBOLD).text_color(t.color(TextEmphasis)).child(title.into())
}

pub fn fact_rows(facts: impl IntoIterator<Item = Fact>, label: f32, t: &Theme) -> Div {
    let m = &t.metrics;
    let muted = t.color(TextTertiary);
    let mut above = SharedString::default();
    let row = move |fact: Fact| {
        let bare = fact.value.is_empty();
        let shown = if fact.label == above { SharedString::default() } else { fact.label.clone() };
        above = fact.label;
        div()
            .flex()
            .gap(px(m.spacing[2]))
            .child(
                div()
                    .debug_selector({
                        let shown = shown.clone();
                        move || format!("fact-label-{shown}")
                    })
                    .w(px(label * m.scale))
                    .flex_none()
                    .text_color(muted)
                    .child(shown),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(m.spacing[0]))
                            .children(fact.status.map(|status| status_dot("status", status, t)))
                            .when(!bare, |e| {
                                e.child(
                                    div()
                                        .debug_selector(|| "fact-value".into())
                                        .max_w_full()
                                        .when(fact.mono, |e| e.font_family(t.terminal_family.clone()))
                                        .when(fact.warn, |e| e.text_color(t.color(StatusWarn)))
                                        .child(fact.value),
                                )
                            })
                            .children(fact.note.map(|note| {
                                div()
                                    .when(bare, |e| e.debug_selector(|| "fact-note".into()))
                                    .max_w_full()
                                    .text_color(muted)
                                    .child(note)
                            }))
                            .children(fact.action),
                    )
                    .children(fact.below.map(|text| {
                        div()
                            .debug_selector(|| "fact-below".into())
                            .text_size(px(m.caption))
                            .text_color(muted)
                            .child(text)
                    })),
            )
    };
    div().flex().flex_col().flex_none().gap(px(m.spacing[0])).children(facts.into_iter().map(row))
}

pub fn fact_sections(sections: impl IntoIterator<Item = (String, Vec<Fact>)>, label: f32, t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(m.spacing[3]))
        .children(sections.into_iter().enumerate().map(|(i, (title, facts))| {
            div()
                .flex()
                .flex_col()
                .gap(px(m.spacing[0]))
                .when(i > 0, |e| e.pt(px(m.spacing[3])).border_t(px(m.separator)).border_color(t.color(Separator)))
                .child(fact_heading(title, t))
                .child(fact_rows(facts, label, t))
        }))
}
