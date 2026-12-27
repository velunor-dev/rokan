//! Mirrors PromptView.swift. An accepted empty field is an answer. Never treat
//! Return as approval for a new host key or a destructive sudo request.
use crate::{
    bridge::Store,
    theme::ThemeColorName::*,
    ui::{self, ButtonKind, ControlSize},
};
use gpui_kit::{Context, Entity, Window, base::input::InputState, div, prelude::*, px};
use rokan_app::{
    i18n::{Arg, label_count, t, tf},
    prompts::{PromptKind, PromptView, SudoAction},
};
fn default_accept(kind: &PromptKind) -> bool {
    !matches!(
        kind,
        PromptKind::HostKey { .. }
            | PromptKind::Sudo {
                action: SudoAction::Uninstall,
                ..
            }
    )
}
pub(crate) struct Prompts {
    store: Entity<Store>,
    prompt: Option<PromptView>,
    fields: Vec<(String, Entity<InputState>)>,
    life: ui::SheetLife,
    error: Option<String>,
}
impl Prompts {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |p, s, cx| {
            if s.read(cx).boot().screen != rokan_app::app::BootScreen::Shell {
                p.prompt = None;
                p.fields.clear();
            }
            cx.notify()
        })
        .detach();
        cx.on_release(|p, cx| p.store.read(cx).core().prompts().cancel_all()).detach();
        Self {
            store,
            prompt: None,
            fields: Vec::new(),
            life: Default::default(),
            error: None,
        }
    }
    fn reply(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &self.prompt else { return };
        if self.life.closing() || self.fields.iter().any(|(_, i)| i.read(cx).is_composing()) {
            return;
        }
        let prompts = self.store.read(cx).core().prompts();
        let values = self.fields.iter().map(|(_, field)| {
            let value = ui::input_value(field, cx).to_string();
            ui::fill_input(field, "", w, cx);
            value
        });
        let result = match prompt.kind {
            PromptKind::HostKey { .. } => prompts.answer_host_key(prompt.id, accept),
            PromptKind::Keyboard { .. } => {
                let values = values.collect();
                prompts.answer_keyboard(prompt.id, accept.then_some(values))
            }
            _ => prompts.answer_password(prompt.id, values.into_iter().next().filter(|_| accept)),
        };
        self.error = result.err().map(|e| e.to_string());
        if self.error.is_none() {
            self.life.close(cx);
        }
        cx.notify()
    }
    fn show(&mut self, p: PromptView, w: &mut Window, cx: &mut Context<Self>) {
        self.fields.clear();
        self.life = Default::default();
        self.error = None;
        let sudo = matches!(p.kind, PromptKind::Sudo { .. });
        let mut field = |label: String, masked| {
            let input = ui::input_state(label.clone(), if sudo { label.clone() } else { String::new() }, masked, w, cx);
            self.fields.push((label, input));
        };
        match &p.kind {
            PromptKind::HostKey { .. } => {}
            PromptKind::Keyboard { fields, .. } => {
                for f in fields {
                    field(f.label.clone(), !f.echo)
                }
            }
            PromptKind::Password { .. } => field(t("ui-auth-password"), true),
            PromptKind::Sudo { .. } => field(t("ui-prompt-sudo-password"), true),
        }
        self.prompt = Some(p)
    }
}
impl Render for Prompts {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = &self.store.read(cx).prompts().pending;
        if let Some(next) = pending.first() {
            if self.prompt.as_ref().map(|p| p.id) != Some(next.id) {
                self.show(next.clone(), w, cx)
            }
        } else if self.prompt.is_some() {
            self.life.close(cx);
        }
        let Some(p) = &self.prompt else { return div().into_any_element() };
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let sudo = matches!(p.kind, PromptKind::Sudo { .. });
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[2]))
            .on_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| {
                if e.keystroke.key == "enter" && !e.is_held {
                    let accept = s.prompt.as_ref().is_some_and(|p| default_accept(&p.kind));
                    s.reply(accept, w, cx);
                    cx.stop_propagation();
                }
            }))
            .max_h(if sudo {
                ui::dialog_room(w, theme).height - px(m.h56 + m.editor_footer_height + m.spacing[3] + m.spacing[4])
            } else {
                px(m.editor_advanced_height)
            })
            .when(sudo, |e| e.pb(px(m.spacing[0])));
        let (title, action) = match &p.kind {
            PromptKind::HostKey {
                host,
                port,
                algorithm,
                fingerprint,
            } => {
                fields = fields
                    .child(tf("ui-prompt-hostkey-note", &[("name", Arg::Str(p.name.clone()))]))
                    .child(ui::key_value_line("address", t("ui-login-address"), format!("{host}:{port}"), true, theme))
                    .child(format!("{} · {algorithm}", t("ui-hostkey-fingerprint")))
                    .child(div().font_family(theme.terminal_family.clone()).child(fingerprint.clone()))
                    .child(t("ui-prompt-hostkey-save"));
                (t("ui-prompt-hostkey-title"), "ui-prompt-trust")
            }
            PromptKind::Keyboard { title, instructions, .. } => {
                if !instructions.is_empty() {
                    fields = fields.child(instructions.clone())
                }
                (if title.is_empty() { t("ui-prompt-auth-title") } else { title.clone() }, "ui-prompt-submit")
            }
            PromptKind::Password { user } => {
                fields = fields.child(ui::key_value_line("user", t("ui-editor-user"), user.clone(), false, theme));
                (t("ui-prompt-password-title"), "ui-prompt-submit")
            }
            PromptKind::Sudo { user, action, .. } => {
                let (key, submit) = match action {
                    SudoAction::Install => ("prompt-sudo-install", "ui-agent-install"),
                    SudoAction::Authorize => ("prompt-sudo-authorize", "ui-agent-authorize"),
                    SudoAction::Uninstall => ("prompt-sudo-uninstall", "monitor-agent-uninstall-action"),
                };
                fields = fields.child(tf(key, &[("user", Arg::Str(user.clone())), ("host", Arg::Str(p.name.clone()))]));
                (t("prompt-sudo-title"), submit)
            }
        };
        for (i, (label, input)) in self.fields.iter().enumerate() {
            let mut field = ui::text_input(input, theme).label(label.clone());
            if matches!(p.kind, PromptKind::Sudo { wrong: true, .. }) {
                field = field.error(t("prompt-sudo-wrong"));
            }
            fields = fields.child(div().id(("auth", i)).child(field.build()))
        }
        if sudo {
            fields = fields.child(
                div()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(t("prompt-sudo-note")),
            );
        }
        let more = store.prompts().pending.len().saturating_sub(1);
        if more > 0 && !sudo {
            fields = fields.child(
                div()
                    .text_color(theme.color(TextTertiary))
                    .child(label_count("ui-prompt-more-n".into(), more as u32)),
            )
        }
        if let Some(err) = &self.error {
            fields = fields.child(ui::error_text("prompt-error", err.clone(), theme))
        }
        let submit = default_accept(&p.kind);
        let button = |key: &'static str, yes, kind| {
            ui::button(t(key), kind, ControlSize::Regular)
                .id(key)
                .disabled(self.life.closing())
                .on_click(cx.listener(move |s, _, w, cx| s.reply(yes, w, cx)))
                .build(theme)
        };
        let actions = ui::actions_row(theme)
            .when(sudo, |e| {
                e.w_full()
                    .items_center()
                    .when(more > 0, |e| {
                        e.child(
                            div()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextSecondary))
                                .child(label_count("ui-prompt-more-n".into(), more as u32)),
                        )
                    })
                    .child(div().flex_1())
            })
            .child(button("ui-cancel", false, if submit { ButtonKind::Secondary } else { ButtonKind::Primary }))
            .child(button(action, true, if !submit && sudo { ButtonKind::Danger } else { ButtonKind::Primary }));
        ui::form_dialog(
            title,
            (!sudo && !matches!(p.kind, PromptKind::HostKey { .. })).then(|| p.name.clone().into()),
            ui::scroll("auth-fields", fields, ui::ScrollAxis::Vertical),
            actions,
            theme,
            cx.listener(move |s, yes: &bool, w, cx| s.reply(*yes && submit, w, cx)),
        )
        .id(("authentication", p.id))
        .above(1)
        .width(if sudo { 14. * m.spacing[6] } else { m.editor_simple_width })
        .life(self.life)
        .on_exit(cx.listener(|s, _, _, _| {
            s.prompt = None;
            s.fields.clear()
        }))
        .into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::shutdown,
        terminal::page::tests::fixture,
    };
    use rokan_app::{
        backend::mock::{MockPrompt, SHOWCASE_HOSTS},
        hosts::HostStatus,
        prompts::SudoAction,
    };
    #[gpui_kit::test]
    fn prompt_modal_answers(cx: &mut gpui_kit::TestAppContext) {
        let (store, _, core, cx) = fixture(cx);
        for step in [MockPrompt::Password, MockPrompt::Keyboard, MockPrompt::HostKey] {
            core.mock_prompt_next(step);
            core.sessions().connect(SHOWCASE_HOSTS[8].to_string());
            wait_until(cx, |cx| store.read_with(cx, |s, _| !s.prompts().pending.is_empty()));
            draw(cx);
            draw(cx);
            let asked = store.read_with(cx, |s, _| matches!(s.prompts().pending[0].kind, PromptKind::HostKey { .. }));
            assert_eq!(cx.debug_bounds("sheet-subtitle").is_none(), asked);
            cx.simulate_keystrokes("enter");
            wait_until(cx, |cx| store.read_with(cx, |s, _| s.prompts().pending.is_empty()));
        }
        let host = SHOWCASE_HOSTS[4].to_string();
        core.mock_prompt_next(MockPrompt::HostKey);
        core.sessions().connect(host.clone());
        wait_until(cx, |cx| store.read_with(cx, |s, _| !s.prompts().pending.is_empty()));
        draw(cx);
        crate::shot::tab_to("ui-prompt-trust", cx);
        crate::shot::press("enter", cx);
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.prompts().pending.is_empty()));
        let status = || core.hosts().row(host.clone()).unwrap().status;
        wait_until(cx, |_| !matches!(status(), HostStatus::Connecting { .. }));
        assert!(!matches!(status(), HostStatus::Connected { .. }), "Enter never trusts a host key");
        assert!(!default_accept(&PromptKind::Sudo {
            user: "root".into(),
            action: SudoAction::Uninstall,
            wrong: false
        }));
        shutdown(&store, cx);
    }
}
