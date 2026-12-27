//! Mirrors LoginFailureSheet.swift. A reconnect can replace a failure while the
//! asynchronous password lookup is outstanding.
use super::{banners::Sheet, page::*};
pub(super) fn auto_show(id: &str, generation: u64, focused: &str, shown: Option<u64>) -> bool {
    id == focused && shown != Some(generation)
}
fn methods(values: &[String]) -> String {
    values
        .iter()
        .map(|v| match v.as_str() {
            "password" => t("ui-auth-password"),
            "publickey" => t("ui-editor-auth-key"),
            "keyboard-interactive" => t("ui-auth-keyboard"),
            _ => v.clone(),
        })
        .collect::<Vec<_>>()
        .join(&t("list-separator"))
}
impl TerminalPage {
    pub(super) fn login(&mut self, id: String, generation: u64, failure: LoginFailure, cx: &mut Context<Self>) {
        self.logins.insert(id.clone(), generation);
        self.sheet = Some(Sheet::Login(id.clone(), generation, failure, false));
        self.life = Default::default();
        let sessions = self.store.read(cx).core().sessions();
        cx.spawn(async move |weak, cx| {
            if sessions.login_password_missing(id.clone(), generation).await {
                let _ = weak.update(cx, |p, cx| {
                    if let Some(Sheet::Login(key, g, _, missing)) = &mut p.sheet
                        && *key == id
                        && *g == generation
                    {
                        *missing = true;
                        cx.notify()
                    }
                });
            }
        })
        .detach();
        cx.notify()
    }
    pub(super) fn login_view(&self, f: &LoginFailure, missing: bool, cx: &Context<Self>) -> AnyElement {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let mut rows = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[1]))
            .when(missing, |e| e.child(t("ui-login-no-password")));
        for (label, value) in [
            ("ui-login-address", f.address.clone()),
            ("ui-login-attempted", methods(&f.attempted)),
            ("ui-login-available", methods(&f.remaining)),
            ("ui-login-server", f.banner.clone().unwrap_or_else(|| t("ui-login-no-banner"))),
        ] {
            rows = rows.child(ui::key_value_line(label, t(label), value, false, theme))
        }
        let raw = f.raw.clone();
        let fields = rows
            .child(t("ui-login-raw"))
            .child(ui::scroll("login-response", div().max_h(px(m.h32 * 4.)), ui::ScrollAxis::Vertical).child(base::SelectableText::new("raw", raw.clone())));
        let connection = f.connection.clone();
        let buttons = div()
            .flex()
            .gap(px(m.spacing[1]))
            .child(
                ui::button(t("ui-login-copy"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .on_click(move |_, _, cx| ui::clipboard::copy(raw.clone(), cx))
                    .build(theme),
            )
            .child(
                ui::button(t("ui-host-login-edit"), ui::ButtonKind::Primary, ui::ControlSize::Regular)
                    .disabled(self.life.closing())
                    .on_click(cx.listener(move |p, _, w, cx| {
                        p.reply(false, w, cx);
                        w.dispatch_action(
                            Box::new(crate::shortcuts::OpenEditor {
                                id: Some(connection.clone()),
                                ..Default::default()
                            }),
                            cx,
                        );
                    }))
                    .own_enter()
                    .build(theme),
            )
            .child(self.dismiss("ui-close", cx));
        ui::form_dialog(
            t("ui-host-login-failed"),
            None,
            fields,
            buttons,
            theme,
            cx.listener(|p, _, w, cx| p.reply(false, w, cx)),
        )
        .life(self.life)
        .on_exit(Self::sheet_exit(cx))
        .into_any_element()
    }
}
#[test]
fn login_failure_sheet_autoshows_for_focused() {
    for (focus, shown, expected) in [("a", None, true), ("b", None, false), ("a", Some(1), false), ("a", Some(0), true)] {
        assert_eq!(auto_show("a", 1, focus, shown), expected);
    }
}

#[cfg(test)]
impl TerminalPage {
    pub(crate) fn show_login_failure(&mut self, connection: String, cx: &mut Context<Self>) {
        let failure = LoginFailure {
            address: self.store.read(cx).core().hosts().address(connection.clone()),
            connection,
            banner: None,
            attempted: vec!["password".into()],
            remaining: Vec::new(),
            raw: "Rejected".into(),
        };
        self.sheet = Some(Sheet::Login(String::new(), 0, failure, false));
        cx.notify()
    }
}
