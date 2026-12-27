//! Mirrors RokanViews/Lock/LockView.swift. Consume credentials on submission. The core epoch
//! advances even on repeated locks, unlike the Mac transition count.
//! GPUI owns the editor rope and its rendering buffers. Borrow from the file buffer
//! for set_value and extract directly from the rope into a scoped, erasable string.
//! An async result lands through Guard: it holds the lock epoch the UI showed when the work started (the Store's
//! mirror, so work started after a lock the UI has not caught up with is stale from the start) and, from Tickets,
//! the view's request number. desktop/clippy.toml keeps App::lock_epoch inside lock/ (the Store mirror and the
//! notice poster watch it under an allow) and desktop/scripts/check.sh keeps lock_generation here too.
use crate::ui::qr;
mod create;
pub(crate) mod failure;
pub(crate) mod recovery;
use crate::{bridge::Store, icons::icon, theme::ThemeColorName::*, ui::*};
pub use create::CreateView;
pub(crate) use create::NewPassword;
pub(crate) use failure::{Failure, report};
use gpui_kit::{App, AppContext, Context, Entity, Focusable as _, WeakEntity, Window, base::input::InputState, div, prelude::*, px};
use rokan_app::{
    app::{App as Core, BootAction, BootScreen, Zeroizing},
    app::{PasswordIssue, password_problem, read_words, waiting_forwards, waiting_sessions},
    i18n::{label_count, t},
    icons::Icon as Glyph,
};
use std::{
    cell::Cell,
    io::{self, Read},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

pub(crate) fn read_secret(reader: impl Read, limit: usize) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(limit));
    reader.take(limit as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}
pub(crate) fn choose_file(cx: &App) -> impl Future<Output = Result<Option<PathBuf>, String>> + use<> {
    let picker = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    async move {
        picker
            .await
            .map_err(|e| e.to_string())?
            .map(|v| v.and_then(|mut p| p.pop()))
            .map_err(|e| e.to_string())
    }
}
#[derive(Clone)]
pub(crate) struct Guard {
    core: Arc<Core>,
    epoch: u64,
    ticket: Option<(Tickets, u64)>,
}
impl Guard {
    pub(crate) fn new(store: &Store) -> Self {
        Self::at(store.core(), store.lock_epoch)
    }
    pub(crate) fn at(core: &Arc<Core>, epoch: u64) -> Self {
        Self {
            core: core.clone(),
            epoch,
            ticket: None,
        }
    }
    #[allow(clippy::disallowed_methods)]
    pub(crate) fn valid(&self) -> bool {
        self.core.lock_epoch() == self.epoch && self.ticket.as_ref().is_none_or(|(tickets, n)| tickets.0.get() == *n)
    }
    pub(crate) fn apply<T: 'static, R>(&self, view: &WeakEntity<T>, cx: &mut impl AppContext, f: impl FnOnce(&mut T, &mut Context<T>) -> R) -> Option<R> {
        view.update(cx, |s, cx| self.valid().then(|| f(s, cx))).ok().flatten()
    }
    pub(crate) fn apply_in<T: 'static, R>(
        &self,
        view: &WeakEntity<T>,
        cx: &mut impl AppContext,
        f: impl FnOnce(&mut T, &mut Window, &mut Context<T>) -> R,
    ) -> Option<R> {
        view.update_in(cx, |s, w, cx| self.valid().then(|| f(s, w, cx))).ok().flatten()
    }
}
#[derive(Clone, Default)]
pub(crate) struct Tickets(Rc<Cell<u64>>);
impl Tickets {
    pub(crate) fn next(&self, store: &Store) -> Guard {
        self.cancel();
        self.guard(store)
    }
    pub(crate) fn guard(&self, store: &Store) -> Guard {
        Guard {
            ticket: Some((self.clone(), self.0.get())),
            ..Guard::new(store)
        }
    }
    pub(crate) fn cancel(&self) {
        self.0.set(self.0.get() + 1)
    }
}
pub(crate) fn on_lock<T: 'static>(store: &Entity<Store>, w: &mut Window, cx: &mut Context<T>, clear: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static) {
    let mut epoch = store.read(cx).lock_epoch;
    cx.observe_in(store, w, move |s, store, w, cx| {
        let next = store.read(cx).lock_epoch;
        if next != epoch {
            epoch = next;
            clear(s, w, cx);
            cx.notify();
        }
    })
    .detach();
}
pub(crate) fn take(input: &Entity<InputState>, w: &mut Window, cx: &mut App) -> Zeroizing<String> {
    let value = input_secret(input, cx);
    fill_input(input, "", w, cx);
    value
}
fn title(id: &str, theme: &crate::theme::Theme) -> gpui_kit::Div {
    let m = &theme.metrics;
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(m.spacing[2]))
        .child(icon(Glyph::Lock, px(m.icon * 1.5), theme.color(TextSecondary)))
        .child(
            div()
                .text_size(px(m.title))
                .font_weight(SEMIBOLD)
                .text_color(theme.color(TextEmphasis))
                .child(t(id)),
        )
}
pub struct LockView {
    store: Entity<Store>,
    password: Entity<InputState>,
    words: Entity<InputState>,
    new: Entity<InputState>,
    again: Entity<InputState>,
    forgot: bool,
    boot: bool,
    optional: bool,
    error: Option<String>,
    epoch: u64,
    tickets: Tickets,
    busy: bool,
}
impl LockView {
    pub fn new(store: Entity<Store>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let boot = matches!(store.read(cx).boot().screen, BootScreen::Problem(_));
        let optional = boot && !store.read(cx).boot().lock.password_only;
        let mut field = |id| input_state(t(id), t(id), true, w, cx);
        let password = field("ui-security-password");
        let words = field("ui-lock-recovery-words");
        let new = field(if optional { "ui-boot-recover-password" } else { "ui-lock-new-password" });
        let again = field(if boot { "ui-boot-repeat-password" } else { "ui-lock-repeat-password" });
        for input in [&password, &words, &new, &again] {
            on_enter(input, w, cx, |s, _, _, w, cx| s.submit(w, cx))
        }
        let epoch = store.read(cx).lock_epoch;
        cx.observe_in(&store, w, move |s: &mut Self, store, w, cx| {
            let state = store.read(cx).boot();
            if s.epoch != store.read(cx).lock_epoch || state.screen == BootScreen::Shell {
                s.epoch = store.read(cx).lock_epoch;
                s.clear(w, cx);
            }
            cx.notify()
        })
        .detach();
        if boot { &words } else { &password }.focus_handle(cx).focus(w, cx);
        Self {
            store,
            password,
            words,
            new,
            again,
            forgot: boot,
            boot,
            optional,
            error: None,
            epoch,
            tickets: Tickets::default(),
            busy: false,
        }
    }
    fn clear(&mut self, w: &mut Window, cx: &mut App) {
        self.tickets.cancel();
        self.error = None;
        for f in [&self.password, &self.words, &self.new, &self.again] {
            fill_input(f, "", w, cx)
        }
    }
    fn pick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let guard = self.tickets.next(self.store.read(cx));
        let picker = choose_file(cx);
        cx.spawn_in(w, async move |weak, cx| {
            let result = match picker.await {
                Ok(Some(path)) => {
                    cx.background_executor()
                        .spawn(async move { std::fs::File::open(path).and_then(read_words).map_err(|e| e.to_string()) })
                        .await
                }
                Ok(None) => return,
                Err(e) => Err(e),
            };
            guard.apply_in(&weak, cx, |s, w, cx| {
                match result {
                    Ok(words) => {
                        fill_input(&s.words, words.as_str(), w, cx);
                        s.error = None
                    }
                    Err(e) => s.error = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
    }
    #[allow(clippy::disallowed_methods)]
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let core = self.store.read(cx).core().clone();
        let state = core.state();
        if self.epoch != core.lock_epoch()
            || self.busy
            || state.pending.is_some()
            || state.lock.unlocking
            || !self.forgot && state.lock.waiting
            || [&self.password, &self.words, &self.new, &self.again].iter().any(|i| i.read(cx).is_composing())
        {
            return;
        }
        let forgot = self.forgot;
        let boot = self.boot;
        self.tickets.cancel();
        let epoch = self.epoch;
        let words = take(&self.words, w, cx);
        let password = if forgot {
            let new = take(&self.new, w, cx);
            let again = take(&self.again, w, cx);
            if let Some(issue) = password_problem(!self.optional, new.is_empty(), new == again) {
                self.error = Some(t(match issue {
                    PasswordIssue::Empty => "ui-lock-password-empty",
                    PasswordIssue::Mismatch => "ui-lock-password-mismatch",
                }));
                cx.notify();
                return;
            }
            new
        } else {
            let pass = take(&self.password, w, cx);
            if pass.is_empty() {
                return;
            }
            pass
        };
        if boot && !core.begin_boot(BootAction::Recover) {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            if boot {
                let _ = core.recover_at(epoch, words, (!password.is_empty()).then_some(password)).await;
            } else if forgot {
                core.reset_password_at(epoch, words, password).await
            } else {
                core.unlock_at(epoch, password).await
            }
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                cx.notify()
            });
        })
        .detach()
    }
}
impl Render for LockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let state = store.boot();
        let lock = &state.lock;
        let pending = self.busy || lock.unlocking || state.pending.is_some();
        let (action, id) = if self.boot {
            ("ui-boot-recover", "boot-recover")
        } else if self.forgot {
            ("ui-lock-reset", "lock-reset")
        } else {
            ("ui-lock-unlock", "lock-unlock")
        };
        let submit = button(t(action), ButtonKind::Primary, ControlSize::Regular)
            .id(id)
            .disabled(pending || !self.forgot && lock.waiting)
            .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx)))
            .build(theme);
        let switch = button(
            t(if self.forgot { "ui-lock-back" } else { "ui-lock-forgot" }),
            ButtonKind::Text,
            ControlSize::Regular,
        )
        .id(if self.forgot { "lock-back" } else { "lock-forgot" })
        .disabled(pending)
        .on_click(cx.listener(|s, _, w, cx| {
            s.clear(w, cx);
            s.forgot = !s.forgot;
            if s.forgot { &s.words } else { &s.password }.focus_handle(cx).focus(w, cx);
            cx.notify()
        }))
        .build(theme);
        let mut body = div().flex().flex_col().gap(px(m.spacing[3])).w_full();
        if !self.boot {
            body = body
                .w(px(m.min_window_width / 2.))
                .child(title(if self.forgot { "ui-lock-reset-title" } else { "ui-lock-title" }, theme));
        }
        let error = self.error.clone().or_else(|| lock.error.clone());
        let row = || div().flex().items_center().gap(px(m.spacing[1]));
        if self.forgot {
            body = body
                .child(
                    row().child(div().flex_1().child(t("ui-lock-recovery-words"))).child(
                        button(t("ui-lock-read-file"), ButtonKind::Secondary, ControlSize::Compact)
                            .disabled(pending)
                            .on_click(cx.listener(|s, _, w, cx| s.pick(w, cx)))
                            .build(theme),
                    ),
                )
                .child(text_input(&self.words, theme).build())
                .child(
                    text_input(&self.new, theme)
                        .label(t(if self.optional { "ui-boot-recover-password" } else { "ui-lock-new-password" }))
                        .build(),
                )
                .child(
                    text_input(&self.again, theme)
                        .label(t(if self.boot { "ui-boot-repeat-password" } else { "ui-lock-repeat-password" }))
                        .build(),
                )
                .child(
                    row()
                        .when(!self.boot, |e| e.child(switch))
                        .child(div().flex_1())
                        .when(self.boot, |e| e.child(crate::boot::exit(theme)))
                        .child(submit),
                );
        } else {
            let waiting = waiting_sessions(&store.sessions().sessions) + waiting_forwards(&store.features.forwards.read(cx).snapshot.all_rows);
            body = body
                .items_center()
                .child(
                    row()
                        .child(
                            div()
                                .id("lock-password")
                                .w(px(m.detail_width * 0.75))
                                .child(text_input(&self.password, theme).caret_only()),
                        )
                        .child(submit),
                )
                .when(waiting > 0, |e| {
                    e.child(
                        div()
                            .debug_selector(|| "lock-waiting".into())
                            .child(label_count("ui-lock-waiting-n".into(), waiting)),
                    )
                })
                .child(switch);
        }
        body = body.when_some(error, |e, msg| e.child(error_text("lock-error", msg, theme)));
        if self.boot {
            return body;
        }
        body = body.when_some(lock.password_note.clone(), |e, note| e.child(error_text("lock-note", note, theme)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().flex().items_center().justify_center().child(body))
            .child(
                row()
                    .id("lock-counts")
                    .justify_center()
                    .gap(px(m.spacing[3]))
                    .text_size(px(m.caption))
                    .bg(theme.color(Panel))
                    .h(px(m.h24))
                    .px(px(m.spacing[2]))
                    .border_t(px(m.separator))
                    .border_color(theme.color(Separator))
                    .text_color(theme.color(TextSecondary))
                    .child(crate::overview::arg("ui-status-sessions", "n", store.sessions().sessions.len().to_string()))
                    .child(label_count("ui-lock-notifications".into(), store.activity().unread_alerts)),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{TestAppContext, test::TestWindowExt};
    use rokan_app::backend::mock::MockScenario;
    #[gpui_kit::test]
    fn guard_drops_results_after_a_lock_or_a_newer_request(cx: &mut TestAppContext) {
        let (s, shell, cx) = open(cx, MockScenario::Locked);
        let view = shell.downgrade();
        let tickets = Tickets::default();
        let (first, plain) = s.read_with(cx, |s, _| (tickets.next(s), Guard::new(s)));
        let (second, current) = s.read_with(cx, |s, _| (tickets.next(s), tickets.guard(s)));
        assert!(!first.valid() && second.valid() && current.valid() && plain.valid());
        assert_eq!(cx.update(|_, cx| second.apply(&view, cx, |_, _| 1)), Some(1));
        assert_eq!(cx.update(|_, cx| first.apply(&view, cx, |_, _| 1)), None);
        let core = s.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.lock());
        let behind = s.read_with(cx, |s, _| Guard::new(s));
        assert_eq!([plain.valid(), second.valid(), behind.valid()], [false; 3]);
        assert_eq!(cx.update(|_, cx| plain.apply(&view, cx, |_, _| 1)), None);
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn repeated_lock_clears_pending_input(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, MockScenario::Locked);
        let view = cx.update(|w, cx| cx.new(|cx| LockView::new(s.clone(), w, cx)));
        let core = s.read_with(cx, |s, _| s.core().clone());
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                for input in [&v.password, &v.words, &v.new, &v.again] {
                    fill_input(input, "old", w, cx);
                }
            })
        });
        futures::executor::block_on(core.lock());
        wait_until(cx, |cx| {
            view.read_with(cx, |v, cx| {
                [&v.password, &v.words, &v.new, &v.again].iter().all(|i| input_value(i, cx).is_empty())
            })
        });
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn recovery_submission_consumes_words(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, MockScenario::Locked);
        let core = s.read_with(cx, |s, _| s.core().clone());
        let view = cx.update(|w, cx| {
            let view = cx.new(|cx| LockView::new(s.clone(), w, cx));
            view.update(cx, |v, cx| {
                v.forgot = true;
                fill_input(&v.words, "invalid", w, cx);
                for field in [&v.new, &v.again] {
                    fill_input(field, "new", w, cx);
                }
                v.submit(w, cx);
                assert!(input_value(&v.words, cx).is_empty());
            });
            view
        });
        wait_until(cx, |cx| view.read_with(cx, |v, _| !v.busy));
        assert_eq!(core.mock_calls(rokan_app::backend::mock::method::RESET_PASSWORD.into()), 1);
        let lock = core.state().lock;
        assert!(lock.locked && lock.error.is_some());
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn lock_page_unlock_and_wait(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, MockScenario::Locked);
        let core = s.read_with(cx, |s, _| s.core().clone());
        for _ in 0..2 {
            futures::executor::block_on(core.unlock("incorrect".into()));
        }
        draw(cx);
        cx.update(|w, cx| w.input("incorrect", cx));
        cx.simulate_keystrokes("enter");
        wait_until(cx, |cx| s.read_with(cx, |s, _| s.boot().lock.waiting));
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find("lock-unlock").disabled(), Some(true)));
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn actions_disabled_while_locked(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, MockScenario::Locked);
        cx.dispatch_action(crate::shortcuts::NewLocalTerminal);
        cx.dispatch_action(crate::shortcuts::GlobalSearch);
        draw(cx);
        assert!(cx.debug_bounds("search-panel").is_none());
        assert!(s.read_with(cx, |s, _| s.sessions().tabs.is_empty() && s.boot().lock.locked));
        shutdown(&s, cx);
    }
}
