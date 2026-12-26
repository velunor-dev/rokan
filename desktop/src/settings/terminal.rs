//! Mirrors TerminalSection.swift. The local shell belongs to the Windows backend.
//! Segoe UI tabular digits need a larger size to approximate the width of the Mac body digits.
use super::*;

pub(super) const SECTION: Section = Section {
    id: "settings-terminal",
    title: "ui-settings-terminal",
    view: SettingsView::terminal,
};

use rokan_app::settings::{NumberSetting, number_range, step_number};
fn setting(id: &str) -> NumberSetting {
    if id == "ui-scrollback" {
        NumberSetting::Scrollback
    } else {
        NumberSetting::FontSize
    }
}
impl SettingsView {
    pub(super) fn set_number(&mut self, id: &'static str, value: u32, cx: &mut Context<Self>) {
        let r = number_range(setting(id));
        if (r.min..=r.max).contains(&value) {
            self.pick(id, value, cx, async move |m, v| {
                if id == "ui-scrollback" {
                    m.set_scrollback(v).await
                } else {
                    m.set_terminal_font_size(v).await
                }
            })
        }
    }
    fn stepper(&self, id: &'static str, saved: u32, cx: &Context<Self>) -> Div {
        self.number_stepper(id, saved, setting(id), false, cx, move |s, value, cx| s.set_number(id, value, cx))
    }

    pub(crate) fn number_stepper(
        &self,
        id: &'static str,
        saved: u32,
        setting: NumberSetting,
        percent: bool,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, u32, &mut Context<Self>) + Copy + 'static,
    ) -> Div {
        let theme = self.theme(cx);
        let range = number_range(setting);
        let value = *self.pending(id).unwrap_or(&saved);
        let m = &theme.metrics;
        let mut text = rokan_app::format::count(value.into());
        if percent {
            text.push('%')
        }
        let press = move |s: &mut Self, up: bool, cx: &mut Context<Self>| {
            let value = *s.pending(id).unwrap_or(&value);
            if let Some(next) = step_number(setting, value, up) {
                change(s, next, cx)
            }
        };
        let button = |plus: bool| {
            let disabled = if plus { value >= range.max } else { value <= range.min };
            let key = gpui_kit::ElementId::from((id, usize::from(plus)));
            let label = format!("{} {} {}", t(id), text, if plus { "+" } else { "−" });
            let glyph = if plus { Glyph::Plus } else { Glyph::Minus };
            ui::icon_button(label, glyph, ui::IconButtonSize::Inline)
                .id(key)
                .frame(m.h32, m.radius)
                .look(ui::IconLook::Tool)
                .ink(Text)
                .disabled(disabled)
                .on_click(cx.listener(move |s, _, _, cx| press(s, plus, cx)))
                .press()
                .build(theme)
        };
        div()
            .flex()
            .items_center()
            .rounded(px(m.radius))
            .border(px(m.separator))
            .border_color(theme.color(Separator))
            .child(button(false))
            .child(
                div()
                    .px(px(m.spacing[1]))
                    .text_size(px(if cfg!(windows) { m.title } else { m.body }))
                    .font_features(ui::numeric())
                    .text_color(theme.color(TextEmphasis))
                    .child(text.clone()),
            )
            .child(button(true))
            .on_key_down(cx.listener(move |s, e: &gpui_kit::KeyDownEvent, _, cx| {
                let up = match e.keystroke.key.as_str() {
                    "up" | "right" => true,
                    "down" | "left" => false,
                    _ => return,
                };
                press(s, up, cx);
                cx.stop_propagation()
            }))
    }

    fn terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let font = self.font_picker(true, w, cx);
        let p = self.store.read(cx).settings();
        let size = self.stepper("ui-terminal-font-size", p.terminal_font_size, cx);
        let scroll = self.stepper("ui-scrollback", p.scrollback, cx);
        let osc = self.toggle("ui-osc52-write", p.osc52_write, cx, |s, v, cx| {
            s.pick("ui-osc52-write", v, cx, async |m, v| m.set_osc52_write(v).await)
        });
        let meta = self.toggle("ui-option-as-meta", p.option_as_meta, cx, |s, v, cx| {
            s.pick("ui-option-as-meta", v, cx, async |m, v| m.set_option_as_meta(v).await)
        });
        let rows = vec![
            self.row("ui-scrollback", Some(t("ui-scrollback-hint")), scroll, cx),
            self.row("ui-osc52-write", Some(t("ui-osc52-write-hint")), osc, cx),
            self.row(
                "ui-option-as-meta",
                None,
                ui::tooltip("option-meta-tip", t("ui-tip-option-meta"), meta, self.theme(cx)),
                cx,
            ),
            #[cfg(windows)]
            self.shell_row(cx),
        ];
        self.groups(cx)
            .child(self.group(
                "ui-terminal-font",
                [
                    self.row("ui-terminal-font", Some(t("ui-terminal-font-hint")), font, cx),
                    self.row("ui-terminal-font-size", None, size, cx),
                ],
                w,
                cx,
            ))
            .child(self.group("ui-settings-behavior", rows, w, cx))
    }

    #[cfg(windows)]
    fn shell_row(&self, cx: &Context<Self>) -> Div {
        use rokan_app::settings::LocalShell::*;
        let values = [Auto, PowerShell, Cmd, Wsl];
        let current = self.pending("ui-local-shell").unwrap_or(&self.store.read(cx).settings().local_shell);
        let selected = values.iter().position(|v| v == current).unwrap_or_default();
        let choices = ["ui-local-shell-auto", "ui-local-shell-powershell", "ui-local-shell-cmd", "ui-local-shell-wsl"]
            .map(|id| ui::Choice::new(t(id)))
            .into();
        let control = ui::dropdown(
            t("ui-local-shell"),
            choices,
            selected,
            self.theme(cx),
            cx.listener(move |s, i: &usize, _, cx| s.pick("ui-local-shell", values[*i], cx, async |m, v| m.set_local_shell(v).await)),
        );
        self.row("ui-local-shell", Some(t("ui-local-shell-hint")), control, cx)
    }
}
