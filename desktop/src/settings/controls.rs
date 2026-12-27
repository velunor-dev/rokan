//! Mirrors Controls.swift. Serialize writes per row and retain only the latest requested
//! value while the backend is writing, so rapid stepper clicks cannot commit out of order.
use super::*;

#[derive(Default)]
pub(crate) struct PickStatus {
    pub(crate) pending: Option<Box<dyn std::any::Any>>,
    pub(crate) error: Option<String>,
}

impl SettingsView {
    pub(crate) fn pending<V: 'static>(&self, id: &str) -> Option<&V> {
        self.picks.get(id)?.pending.as_ref()?.downcast_ref()
    }
    pub(super) fn error(&self, id: &str) -> Option<&str> {
        self.picks.get(id)?.error.as_deref()
    }
    pub(crate) fn pick<V: Clone + Eq + 'static>(
        &mut self,
        id: &'static str,
        mut value: V,
        cx: &mut Context<Self>,
        save: impl AsyncFn(Arc<SettingsModel>, V) -> Result<(), AppError> + 'static,
    ) {
        let status = self.picks.entry(id).or_default();
        status.error = None;
        cx.notify();
        if status.pending.replace(Box::new(value.clone())).is_some() {
            return;
        }
        let model = self.model(cx);
        cx.spawn(async move |view, cx| {
            loop {
                let result = save(model.clone(), value.clone()).await;
                let Ok(Some(next)) = view.update(cx, |s, cx| {
                    if let Some(next) = s.pending::<V>(id)
                        && next != &value
                    {
                        return Some(next.clone());
                    }
                    let status = s.picks.entry(id).or_default();
                    status.pending = None;
                    status.error = result.err().map(|e| e.to_string());
                    cx.notify();
                    None
                }) else {
                    break;
                };
                value = next;
            }
        })
        .detach();
    }

    pub(super) fn header(&self, cx: &App) -> Div {
        let theme = self.theme(cx);
        div().flex().items_center().justify_between().child(
            div()
                .text_color(theme.color(TextEmphasis))
                .text_size(px(theme.metrics.dialog_title))
                .line_height(px(theme.metrics.dialog_title + theme.metrics.spacing[0]))
                .font_weight(ui::SEMIBOLD)
                .child(t(SECTIONS[self.category].title)),
        )
    }

    pub(super) fn icon_action(
        &self,
        id: gpui_kit::ElementId,
        label: String,
        glyph: Glyph,
        disabled: bool,
        cx: &Context<Self>,
        click: impl Fn(&mut Self, &gpui_kit::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> ui::IconFace {
        ui::icon_button(label, glyph, ui::IconButtonSize::Inline)
            .id(id)
            .look(ui::IconLook::Tool)
            .disabled(disabled)
            .on_click(cx.listener(click))
            .press()
            .build(self.theme(cx))
    }

    pub(crate) fn groups(&self, cx: &App) -> Div {
        let m = &self.theme(cx).metrics;
        let gap = if SECTIONS[self.category].id == crate::cloud::account::SECTION.id {
            m.spacing[5]
        } else {
            m.spacing[4]
        };
        div().flex().flex_col().gap(px(gap)).child(self.header(cx).mb(px(m.spacing[5] - gap)))
    }

    pub(crate) fn group(&self, id: &'static str, rows: impl IntoIterator<Item = Div>, w: &Window, cx: &App) -> Div {
        group(self.anchored(id), id, rows, w, self.theme(cx))
    }

    pub(crate) fn group_with_hint(&self, id: &'static str, hint: String, rows: impl IntoIterator<Item = Div>, w: &Window, cx: &App) -> Div {
        group_content(self.anchored(id), id, Some(hint), rows, w, self.theme(cx))
    }

    pub(crate) fn row(&self, id: &str, hint: Option<String>, control: impl IntoElement, cx: &App) -> Div {
        row(self.anchored(id), id, hint, self.error(id), self.theme(cx)).child(control)
    }

    pub(crate) fn toggle(
        &self,
        id: &'static str,
        checked: bool,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> ui::Outlined<base::Switch> {
        let checked = self.pending(id).copied().unwrap_or(checked);
        let handler = cx.listener(move |s, on: &bool, _, cx| change(s, *on, cx));
        ui::toggle(t(id), checked, ButtonState::Normal, self.theme(cx)).on_change(move |on, _, w, cx| handler(&on, w, cx))
    }

    pub(super) fn segments(
        &self,
        id: &'static str,
        labels: Vec<String>,
        selected: usize,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
    ) -> ui::Strip {
        ui::seg_control(
            id,
            labels.into_iter().map(ui::Choice::new).collect(),
            selected,
            ControlSize::Regular,
            self.theme(cx),
            cx.listener(move |s, i: &usize, _, cx| change(s, *i, cx)),
        )
    }
}

pub(crate) fn group(base: Div, id: &'static str, rows: impl IntoIterator<Item = Div>, w: &Window, theme: &Theme) -> Div {
    group_content(base, id, None, rows, w, theme)
}
fn group_content(base: Div, id: &'static str, hint: Option<String>, rows: impl IntoIterator<Item = Div>, w: &Window, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let line = px(m.separator / w.scale_factor());
    base.debug_selector(move || id.into())
        .flex()
        .flex_col()
        .flex_none()
        .gap(line)
        .rounded(px(m.radius_panel))
        .overflow_hidden()
        .bg(theme.color(Separator))
        .child(
            div()
                .id(id)
                .role(gpui_kit::Role::Heading)
                .debug_selector(move || format!("{id}-heading"))
                .min_h(px(m.h32))
                .flex()
                .items_center()
                .px(px(m.spacing[3]))
                .bg(theme.color(Panel))
                .map(ui::heading(theme))
                .child(t(id))
                .when_some(hint, |e, hint| {
                    e.child(div().flex_1()).child(div().font_weight(gpui_kit::FontWeight::NORMAL).child(hint))
                }),
        )
        .children(rows.into_iter().map(|row| row.bg(theme.color(Panel))))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(m.radius_panel))
                .border(line)
                .border_color(theme.color(Separator)),
        )
}

pub(crate) fn row(base: Div, id: &str, hint: Option<String>, error: Option<&str>, theme: &Theme) -> Div {
    let m = &theme.metrics;

    let tall = hint.is_some() || error.is_some();
    base.line_height(px(m.body + m.spacing[0]))
        .flex()
        .items_center()
        .gap(px(m.spacing[4]))
        .px(px(m.spacing[3]))
        .min_h(px(if tall { m.h56 } else { m.h40 }))
        .py(px(m.spacing[usize::from(tall)]))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(m.spacing[0]))
                .child(div().text_color(theme.color(TextEmphasis)).font_weight(ui::MEDIUM).child(t(match id {
                    "ui-terminal-font" => "ui-settings-font",
                    "ui-terminal-font-size" => "ui-settings-font-size",
                    _ => id,
                })))
                .when_some(hint, |d, h| {
                    d.child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(h))
                })
                .when_some(error, |d, e| {
                    d.child(ui::error_text_small(format!("{id}-error"), e.to_owned(), theme).debug_selector(|| format!("{id}-error")))
                }),
        )
}
