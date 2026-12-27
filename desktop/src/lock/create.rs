//! A new lock password for a computer whose key store only keeps password-protected keys: the first-run page, and the
//! two fields that the reset and restore confirmations add. Their action stays disabled until both fields match.
use super::*;

pub(crate) struct NewPassword {
    new: Entity<InputState>,
    again: Entity<InputState>,
}
impl NewPassword {
    pub(crate) fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let [new, again] = ["ui-lock-new-password", "ui-lock-repeat-password"].map(|id| {
            let input = input_state(t(id), t(id), true, w, cx);
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        });
        Self { new, again }
    }
    pub(crate) fn ready(&self, cx: &App) -> bool {
        let new = input_secret(&self.new, cx);
        password_problem(true, new.is_empty(), new == input_secret(&self.again, cx)).is_none()
    }
    pub(crate) fn take(&self, w: &mut Window, cx: &mut App) -> Zeroizing<String> {
        take(&self.again, w, cx);
        take(&self.new, w, cx)
    }
    pub(crate) fn fields(&self, theme: &crate::theme::Theme, cx: &App) -> gpui_kit::Div {
        let differs = !input_secret(&self.new, cx).starts_with(input_secret(&self.again, cx).as_str());
        vstack(theme.metrics.spacing[2])
            .w_full()
            .child(text_input(&self.new, theme).label(t("ui-lock-new-password")).build())
            .child(text_input(&self.again, theme).label(t("ui-lock-repeat-password")).build())
            .when(differs, |e| {
                e.child(error_text("new-password-error", t("ui-lock-password-mismatch"), theme).debug_selector(|| "new-password-error".into()))
            })
    }
}

pub struct CreateView {
    store: Entity<Store>,
    password: Entity<NewPassword>,
}
impl CreateView {
    pub fn new(store: Entity<Store>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| NewPassword::new(w, cx));
        cx.observe(&password, |_, _, cx| cx.notify()).detach();
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let (new, again) = password.read_with(cx, |p, _| (p.new.clone(), p.again.clone()));
        for input in [&new, &again] {
            on_enter(input, w, cx, |s: &mut Self, _, _, w, cx| s.submit(w, cx))
        }
        new.focus_handle(cx).focus(w, cx);
        Self { store, password }
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let core = self.store.read(cx).core().clone();
        if !self.password.read(cx).ready(cx) || !core.begin_boot(BootAction::Create) {
            return;
        }
        let password = std::mem::take(&mut *self.password.update(cx, |p, cx| p.take(w, cx)));
        cx.spawn(async move |_, _| {
            let _ = core.create_vault(password).await;
        })
        .detach()
    }
}
impl Render for CreateView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let state = store.boot();
        let password = self.password.read(cx);
        vstack(m.spacing[3])
            .w(px(m.min_window_width / 2.))
            .child(title("ui-boot-password-title", theme))
            .child(div().text_color(theme.color(TextSecondary)).child(t("ui-boot-password-note")))
            .child(password.fields(theme, cx))
            .child(
                hstack(m.spacing[1]).child(div().flex_1()).child(crate::boot::exit(theme)).child(
                    button(t("ui-boot-password-set"), ButtonKind::Primary, ControlSize::Regular)
                        .id("boot-create")
                        .disabled(state.pending.is_some() || !password.ready(cx))
                        .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx)))
                        .build(theme),
                ),
            )
            .children(state.failure.as_ref().map(|e| error_text("boot-error", e.message.clone(), theme)))
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{
        Modifiers, TestAppContext, VisualTestContext,
        test::{TestQueryExt, TestWindowExt},
    };
    use rokan_app::{
        app::BootScreen,
        backend::mock::{MockScenario, method},
        i18n::t,
    };
    fn fill(cx: &mut VisualTestContext, label: &str, value: &str) {
        let input = cx.update(|w, _| w.find_by_label(&t(label)).bounds().center());
        cx.simulate_click(input, Modifiers::none());
        cx.update(|w, cx| w.input(value, cx));
        draw(cx);
    }
    fn disabled(cx: &mut VisualTestContext, id: &'static str) -> bool {
        cx.update(|w, _| w.find(id).disabled() == Some(true))
    }
    #[gpui_kit::test]
    fn first_password_leads_to_welcome(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, MockScenario::PasswordNeeded);
        let core = s.read_with(cx, |s, _| s.core().clone());
        assert!(disabled(cx, "boot-create"));
        cx.update(|w, cx| w.input("first", cx));
        draw(cx);
        assert!(disabled(cx, "boot-create"));
        fill(cx, "ui-lock-repeat-password", "firsd");
        cx.simulate_keystrokes("enter");
        assert!(cx.debug_bounds("new-password-error").is_some());
        assert!(disabled(cx, "boot-create"));
        assert_eq!(core.mock_calls(method::CREATE_VAULT.into()), 0);
        cx.simulate_keystrokes("backspace");
        cx.update(|w, cx| w.input("t", cx));
        draw(cx);
        cx.update(|w, cx| w.click("boot-create", cx));
        wait_until(cx, |cx| s.read_with(cx, |s, _| s.boot().screen == BootScreen::Welcome));
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn reset_asks_for_a_password_here(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, MockScenario::RootMissing);
        let core = s.read_with(cx, |s, _| s.core().clone());
        core.mock_password_only();
        cx.update(|w, cx| w.click("boot-reset", cx));
        draw(cx);
        assert!(disabled(cx, "dialog-confirm"));
        fill(cx, "ui-lock-new-password", "p");
        assert!(disabled(cx, "dialog-confirm"));
        fill(cx, "ui-lock-repeat-password", "p");
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        wait_until(cx, |cx| s.read_with(cx, |s, _| s.boot().screen == BootScreen::Welcome));
        assert!(core.state().lock.password);
        shutdown(&s, cx);
    }
}
