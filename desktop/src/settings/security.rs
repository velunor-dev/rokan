//! Mirrors Settings/SecuritySection.swift. One presentation owns all input state and
//! transient credentials. A lock generation change also invalidates native pickers.
//! A user close (cancel, Esc, done, success) answers what the sheet owes at once and clears the presentation when the
//! exit ends; a lock clears it at once.
use crate::{
    bridge::Store,
    lock::{self, recovery::Recovery},
    theme::ThemeColorName::*,
    ui::*,
};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, base::input::InputState, div, prelude::*, px};
use rokan_app::{
    app::{App as Core, AppError, RecoveryKey, RootChangeOutcome},
    deployments::{ActionPrompt, PromptAnswer, RevokeStep},
    i18n::{label_count, t},
    keys::{DeployTargetView, KnownHostRow},
    settings::IDLE_MINUTES,
};
use std::sync::Arc;

pub(super) const SECTION: super::Section = super::Section {
    id: "settings-security",
    title: "ui-settings-security",
    view: |view, w, cx| {
        let vault = mount(Page::Security, &view.store, w, cx);
        view.vault = Some(vault.downgrade());
        if std::mem::take(&mut view.recovery) {
            vault.update(cx, |v, cx| v.open(Sheet::Recovery, w, cx));
        }
        if let Some(target) = view.target.take() {
            vault.update(cx, |v, cx| {
                v.anchor = Some(target);
                cx.notify();
            });
        }
        view.groups(cx).child(vault)
    },
};

pub fn section(store: &Entity<Store>, window: &mut Window, cx: &mut App) -> AnyElement {
    mount(Page::Security, store, window, cx).into_any_element()
}
pub(super) fn mount(page: Page, store: &Entity<Store>, window: &mut Window, cx: &mut App) -> Entity<Vault> {
    window.use_keyed_state(("vault-section", page as usize), cx, |w, cx| Vault::new(store.clone(), page, w, cx))
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Security,
    Keys,
    Detail,
    Root,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sheet {
    Set,
    Change,
    Remove,
    Recovery,
    Root,
    Complete,
    Retry,
    Import,
    Generate,
    Rename,
    Delete,
    Forget,
    Revoke,
}
pub(super) enum Next {
    Close,
    Reveal(RecoveryKey),
    Root(RootChangeOutcome),
    Revoke(RevokeStep),
}
pub(super) struct Vault {
    pub store: Entity<Store>,
    page: Page,
    pub sheet: Option<Sheet>,
    pub busy: bool,
    pub life: SheetLife,
    pub error: Option<String>,
    lock_setting: Option<&'static str>,
    pub tickets: lock::Tickets,
    pub current: Entity<InputState>,
    pub passphrase: Entity<InputState>,
    new_password: Entity<InputState>,
    again: Entity<InputState>,
    pub name: Entity<InputState>,
    pub filter: Entity<InputState>,
    pub recovery: Option<Recovery>,
    pub retry: Option<String>,
    pub file: Option<(String, rokan_app::app::Zeroizing<String>)>,
    pub target: Option<DeployTargetView>,
    pub collapsed: [bool; 5],
    pub width: f32,
    pub known: bool,
    anchor: Option<(String, gpui_kit::ScrollAnchor)>,
    pub key_id: String,
    pub host: Option<KnownHostRow>,
    pub prompt: Option<ActionPrompt>,
}
impl Vault {
    fn new(store: Entity<Store>, page: Page, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut generation = store.read(cx).lock_epoch;
        cx.observe_in(&store, w, move |s: &mut Self, store, w, cx| {
            let state = store.read(cx);
            if state.lock_epoch != generation {
                generation = state.lock_epoch;
                s.close(w, cx);
                fill_input(&s.filter, "", w, cx);
                s.target = None;
            }
            cx.notify();
        })
        .detach();
        let core = store.read(cx).core().clone();
        if matches!(page, Page::Keys | Page::Detail) && !core.state().lock.locked {
            let keys = core.keys();
            cx.spawn(async move |_, _| {
                let _ = keys.reload().await;
            })
            .detach();
        }
        cx.on_release(move |s: &mut Self, cx| s.cancel(&core, cx)).detach();
        let mut input = |id, masked| input_state(t(id), t(id), masked, w, cx);
        let current = input("ui-security-current-password", true);
        let new_password = input("ui-lock-new-password", true);
        let again = input("ui-lock-repeat-password", true);
        let name = input("ui-key-name", false);
        let filter = input("ui-sidebar-filter", false);
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            page,
            sheet: None,
            busy: false,
            life: SheetLife::default(),
            error: None,
            lock_setting: None,
            tickets: Default::default(),
            current,
            passphrase: input_state(t("ui-key-passphrase"), t("ui-key-passphrase"), true, w, cx),
            new_password,
            again,
            name,
            filter,
            recovery: None,
            retry: None,
            file: None,
            target: None,
            collapsed: [false; 5],
            width: 0.,
            known: false,
            anchor: None,
            key_id: String::new(),
            host: None,
            prompt: None,
        }
    }
    fn cancel(&mut self, core: &Arc<Core>, cx: &App) {
        let prompt = self.prompt.take();
        if self.life.closing() {
            return;
        }
        if self.sheet == Some(Sheet::Root) {
            core.keys().change_root_cancel()
        }
        if let Some(prompt) = prompt {
            let core = core.clone();
            cx.spawn(async move |_| {
                let _ = core.answer_revoke(prompt.ticket, PromptAnswer::Cancel).await;
            })
            .detach()
        }
    }
    pub(super) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.life.closing() {
            self.cancel(self.store.read(cx).core(), cx);
            self.life.close(cx);
        }
    }
    pub(super) fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel(self.store.read(cx).core(), cx);
        self.tickets.cancel();
        self.busy = false;
        self.sheet = None;
        self.life = SheetLife::default();
        self.error = None;
        self.lock_setting = None;
        self.recovery = None;
        self.retry = None;
        self.file = None;
        self.host = None;
        self.key_id.clear();
        for f in [&self.passphrase, &self.current, &self.new_password, &self.again, &self.name] {
            fill_input(f, "", w, cx)
        }
        cx.notify()
    }
    pub fn run(&mut self, w: &mut Window, cx: &mut Context<Self>, work: impl AsyncFnOnce(Arc<Core>) -> Result<Next, AppError> + 'static) {
        let core = self.store.read(cx).core().clone();
        if self.busy || core.state().lock.locked {
            return;
        }
        self.busy = true;
        self.error = None;
        let guard = self.tickets.next(self.store.read(cx));
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let result = work(core).await;
            guard.apply_in(&weak, cx, |s, w, cx| {
                s.busy = false;
                match result {
                    Err(e) => s.error = Some(e.to_string()),
                    Ok(Next::Close) if s.sheet.is_some() => s.dismiss(cx),
                    Ok(Next::Close) => s.close(w, cx),
                    Ok(Next::Reveal(key)) => s.recovery = Some(Recovery::new(key)),
                    Ok(Next::Root(outcome)) => {
                        s.recovery = None;
                        s.sheet = Some(match outcome {
                            RootChangeOutcome::Complete => Sheet::Complete,
                            RootChangeOutcome::MarkFailed { root_id } => {
                                s.retry = Some(root_id);
                                Sheet::Retry
                            }
                        })
                    }
                    Ok(Next::Revoke(step)) => s.revoke(step, w, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn revoke(&mut self, step: RevokeStep, w: &mut Window, cx: &mut Context<Self>) {
        match step {
            RevokeStep::Ask { prompt } => {
                self.prompt = Some(prompt);
                self.sheet = Some(Sheet::Revoke);
            }
            RevokeStep::Failed { message } => {
                self.prompt = None;
                self.close(w, cx);
                self.error = Some(message);
            }
            _ if self.sheet.is_some() => {
                self.life.close(cx);
            }
            _ => {}
        }
        cx.notify()
    }
    pub fn open(&mut self, sheet: Sheet, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.store.read(cx).core().state().lock.locked {
            return;
        }
        self.close(w, cx);
        self.sheet = Some(sheet);
        if matches!(sheet, Sheet::Root | Sheet::Recovery) && !self.store.read(cx).boot().lock.password {
            self.submit(w, cx)
        }
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheet else { return };
        if self.busy
            || self.life.closing()
            || [&self.passphrase, &self.current, &self.new_password, &self.again, &self.name]
                .iter()
                .any(|f| f.read(cx).is_composing())
        {
            return;
        }
        if matches!(sheet, Sheet::Root | Sheet::Recovery | Sheet::Retry | Sheet::Complete) {
            self.submit_recovery(sheet, w, cx);
            return;
        }
        if !matches!(sheet, Sheet::Set | Sheet::Change | Sheet::Remove) {
            self.submit_key(sheet, w, cx);
            return;
        }
        let mut current = lock::take(&self.current, w, cx);
        let mut new = lock::take(&self.new_password, w, cx);
        let again = lock::take(&self.again, w, cx);
        use rokan_app::app::{PasswordIssue, password_problem};
        if sheet != Sheet::Set && current.is_empty() {
            self.error = Some(t("ui-security-password-empty"))
        } else if sheet != Sheet::Remove
            && let Some(issue) = password_problem(true, new.is_empty(), new == again)
        {
            self.error = Some(t(match issue {
                PasswordIssue::Empty => "ui-security-password-empty",
                PasswordIssue::Mismatch => "ui-lock-password-mismatch",
            }))
        } else {
            self.run(w, cx, async move |core| {
                if sheet == Sheet::Remove {
                    core.remove_password(std::mem::take(&mut *current)).await?
                } else {
                    core.set_password((sheet == Sheet::Change).then(|| std::mem::take(&mut *current)), std::mem::take(&mut *new))
                        .await?
                }
                Ok(Next::Close)
            });
        }
        cx.notify()
    }
    pub fn opener(&self, sheet: Sheet, id: &'static str, label: &str, cx: &Context<Self>) -> Button {
        let size = if self.page == Page::Security {
            ControlSize::Regular
        } else {
            ControlSize::Compact
        };
        button(t(label), ButtonKind::Secondary, size)
            .id(id)
            .disabled(self.busy)
            .on_click(cx.listener(move |s, _, w, cx| s.open(sheet, w, cx)))
    }
    fn security(&self, w: &Window, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let lock = &store.boot().lock;
        let prefs = store.settings();
        let disabled = !lock.password || self.busy;
        let anchor = |title: &str| super::search::anchored(self.anchor.as_ref(), title);
        let line = |title: &'static str, hint| {
            let down = lock.password
                && match title {
                    "ui-security-idle" => prefs.lock_idle_minutes > 0 && store.idle_unavailable,
                    "ui-security-sleep" => prefs.lock_on_sleep && store.session_lock_unavailable,
                    _ => false,
                };
            let message = down.then(|| t("ui-security-auto-lock-unavailable"));
            let error = self.error.as_deref().filter(|_| self.sheet.is_none() && self.lock_setting == Some(title));
            let error = error.or(message.as_deref());
            super::controls::row(anchor(title), title, hint, error, theme)
        };
        let group = |title, rows: Vec<Div>| super::controls::group(anchor(title), title, rows, w, theme);
        let mut password = line(
            "ui-security-password",
            if lock.password_unknown {
                lock.password_note.clone()
            } else {
                Some(t(if lock.password_only {
                    "ui-security-password-kept"
                } else if lock.password {
                    "ui-security-password-on"
                } else {
                    "ui-security-password-off"
                }))
            },
        );
        if !lock.password_unknown {
            password = if lock.password {
                password
                    .child(
                        self.opener(Sheet::Change, "security-password-change", "ui-security-password-change", cx)
                            .build(theme),
                    )
                    .when(!lock.password_only, |row| {
                        row.child(
                            self.opener(Sheet::Remove, "security-password-remove", "ui-security-password-remove", cx)
                                .build(theme),
                        )
                    })
            } else {
                password.child(self.opener(Sheet::Set, "security-password-set", "ui-security-password-set", cx).build(theme))
            };
        }
        let recovery = if prefs.recovery_saved {
            line("ui-security-recovery", Some(t("ui-security-recovery-saved")))
        } else {
            anchor("ui-security-recovery")
                .flex()
                .items_center()
                .gap(px(m.spacing[4]))
                .px(px(m.spacing[3]))
                .py(px(m.spacing[1]))
                .min_h(px(m.h56))
                .line_height(px(m.body + m.spacing[0]))
                .child(
                    vstack(m.spacing[0])
                        .flex_1()
                        .min_w_0()
                        .child(div().text_color(theme.color(TextEmphasis)).font_weight(MEDIUM).child(t("ui-security-recovery")))
                        .child(
                            hstack(theme.metrics.spacing[1])
                                .text_size(px(m.caption))
                                .text_color(theme.color(StatusWarn))
                                .child(crate::icons::icon(rokan_app::icons::Icon::Warning, px(m.icon_small), theme.color(StatusWarn)))
                                .child(t("ui-security-recovery-unsaved")),
                        ),
                )
        }
        .child(
            self.opener(Sheet::Recovery, "security-recovery-show", "ui-security-recovery-show", cx)
                .disabled(lock.password_unknown || self.busy)
                .build(theme),
        );
        let recovery = div().child(tooltip("security-recovery-tip", t("ui-tip-recovery"), recovery, theme));
        let choices = IDLE_MINUTES.map(|n| {
            Choice::new(if n == 0 {
                t("ui-security-idle-never")
            } else {
                label_count("ui-security-idle-minutes-n".into(), n)
            })
            .disabled(disabled)
        });
        let idle = dropdown(
            t("ui-security-idle"),
            choices.into(),
            IDLE_MINUTES.iter().position(|n| *n == prefs.lock_idle_minutes).unwrap_or_default(),
            theme,
            cx.listener(|s, index: &usize, w, cx| {
                let n = IDLE_MINUTES[*index];
                s.lock_setting = Some("ui-security-idle");
                s.run(w, cx, async move |core| {
                    core.settings().set_lock_idle_minutes(n).await?;
                    Ok(Next::Close)
                })
            }),
        );
        let idle = line("ui-security-idle", (!lock.password).then(|| t("ui-security-set-password-first"))).child(idle);
        let entity = cx.entity().downgrade();
        let sleep = line("ui-security-sleep", None).child(
            toggle(
                t("ui-security-sleep"),
                prefs.lock_on_sleep,
                if disabled { ButtonState::Disabled } else { ButtonState::Normal },
                theme,
            )
            .on_change(move |on, _, w, cx| {
                let _ = entity.update(cx, |s, cx| {
                    s.lock_setting = Some("ui-security-sleep");
                    s.run(w, cx, async move |core| {
                        core.settings().set_lock_on_sleep(on).await?;
                        Ok(Next::Close)
                    })
                });
            }),
        );
        let shortcut = store
            .shortcuts()
            .iter()
            .find(|s| s.action == rokan_app::shortcuts::ShortcutAction::Lock && !s.key.is_empty());
        let now = line("ui-security-lock-now", None).child(
            hstack(m.spacing[2])
                .when_some(shortcut, |e, key| {
                    e.child(
                        div()
                            .text_size(px(m.caption))
                            .text_color(theme.color(TextTertiary))
                            .child(crate::shortcuts::display(key, std::env::consts::OS)),
                    )
                })
                .child(
                    button(t("ui-security-lock"), ButtonKind::Secondary, ControlSize::Regular)
                        .id("security-lock-now")
                        .disabled(disabled)
                        .icon(rokan_app::icons::Icon::Lock)
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.run(w, cx, async |core| {
                                core.lock().await;
                                Ok(Next::Close)
                            })
                        }))
                        .build(theme),
                ),
        );
        vstack(m.spacing[4])
            .child(group("ui-security-credentials", vec![password, recovery]))
            .child(group("ui-security-auto-lock", vec![idle, sleep, now]))
            .child(group(
                "ui-security-while-locked",
                vec![
                    line("ui-security-locked-work", Some(t("ui-security-locked-work-hint"))).child(t("ui-security-locked-work-state")),
                    line("ui-security-locked-notices", None).child(t("ui-security-locked-notices-state")),
                ],
            ))
    }
    fn dialog(&self, sheet: Sheet, w: &Window, cx: &Context<Self>) -> AnyElement {
        let theme = self.store.read(cx).theme();
        let mut fields = vstack(theme.metrics.spacing[2]);
        let mut actions = hstack(theme.metrics.spacing[1]);
        let (title, action) = match sheet {
            Sheet::Set | Sheet::Change | Sheet::Remove => {
                if sheet == Sheet::Set {
                    fields = fields.child(t("ui-security-set-warning")).child(
                        self.opener(Sheet::Recovery, "security-show-recovery", "ui-security-show-recovery-first", cx)
                            .build(theme),
                    );
                } else {
                    fields = fields.child(text_input(&self.current, theme).label(t("ui-security-current-password")).build())
                }
                if sheet != Sheet::Remove {
                    fields = fields
                        .child(text_input(&self.new_password, theme).label(t("ui-lock-new-password")).build())
                        .child(text_input(&self.again, theme).label(t("ui-lock-repeat-password")).build());
                }
                match sheet {
                    Sheet::Set => ("ui-security-set-title", "ui-security-set-confirm"),
                    Sheet::Change => ("ui-security-change-title", "ui-security-change-confirm"),
                    _ => ("ui-security-remove-title", "ui-security-remove-confirm"),
                }
            }
            Sheet::Root | Sheet::Recovery | Sheet::Retry | Sheet::Complete => {
                let (content, buttons, title, action) = self.recovery_view(sheet, w, cx);
                fields = content;
                actions = buttons;
                (title, action)
            }
            Sheet::Generate | Sheet::Rename | Sheet::Import => {
                let title = match sheet {
                    Sheet::Generate => "ui-key-generate",
                    Sheet::Rename => "ui-key-rename",
                    _ => "ui-key-import",
                };
                fields = fields.child(text_input(&self.name, theme).label(t("ui-key-name")).build());
                if sheet == Sheet::Import {
                    fields = fields
                        .child(
                            hstack(theme.metrics.spacing[1])
                                .child(
                                    button(t("ui-key-file"), ButtonKind::Secondary, ControlSize::Regular)
                                        .disabled(self.busy)
                                        .on_click(cx.listener(|s, _, w, cx| s.pick_key(w, cx)))
                                        .build(theme),
                                )
                                .when_some(self.file.as_ref(), |e, f| e.child(f.0.clone())),
                        )
                        .child(text_input(&self.passphrase, theme).label(t("ui-key-passphrase")).build());
                }
                (title, title)
            }
            _ => return self.confirm_key(sheet, cx),
        };
        if let Some(error) = &self.error {
            fields = fields.child(error_text("security-form-error", error.clone(), theme))
        }
        let disabled = self.busy || sheet == Sheet::Import && self.file.is_none();
        actions = actions
            .when(sheet != Sheet::Complete, |e| {
                e.child(
                    button(t("ui-cancel"), ButtonKind::Secondary, ControlSize::Regular)
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| s.dismiss(cx)))
                        .build(theme),
                )
            })
            .child(
                button(
                    t(action),
                    if sheet == Sheet::Remove { ButtonKind::Danger } else { ButtonKind::Primary },
                    ControlSize::Regular,
                )
                .id("vault-confirm")
                .disabled(disabled)
                .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx)))
                .build(theme),
            );
        form_dialog(
            t(title),
            None,
            scroll(
                "vault-form",
                div().max_h(crate::frame::inner_size(w).height * 0.62).child(fields),
                ScrollAxis::Vertical,
            ),
            actions,
            theme,
            cx.listener(move |s, ok: &bool, w, cx| {
                if !s.busy {
                    if *ok {
                        if !disabled && s.recovery.is_none() && !matches!(sheet, Sheet::Retry | Sheet::Complete) {
                            s.submit(w, cx)
                        }
                    } else {
                        s.dismiss(cx)
                    }
                }
            }),
        )
        .life(self.life)
        .on_exit(cx.listener(|s, _, w, cx| s.close(w, cx)))
        .into_any_element()
    }
}
impl Render for Vault {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        if store.boot().lock.locked {
            return div();
        }
        let motion = store.theme().motion;
        let progress = std::array::from_fn(|i| crate::ui::motion::expansion(("key-block", i), !self.collapsed[i], motion, w, cx));
        let content = match self.page {
            Page::Security => self.security(w, cx),
            Page::Keys => self.keys(progress, cx),
            Page::Detail => self.detail(progress, cx),
            Page::Root => self.root_card(cx),
        };
        if let Some((_, anchor)) = self.anchor.take() {
            anchor.scroll_to(w, cx);
        }
        let theme = self.store.read(cx).theme();
        vstack(theme.metrics.spacing[2])
            .w_full()
            .when(self.page == Page::Keys, |e| e.h_full())
            .child(content)
            .when_some(
                self.error.as_ref().filter(|_| self.sheet.is_none() && self.lock_setting.is_none()),
                |e, error| e.child(alert_text("security-error", error.clone(), theme)),
            )
            .when_some(self.sheet, |e, sheet| e.child(self.dialog(sheet, w, cx)))
    }
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::shutdown,
    };
    use gpui_kit::{TestAppContext, VisualTestContext};
    use rokan_app::backend::mock::MockScenario;
    fn showcase(cx: &mut TestAppContext) -> Entity<Store> {
        cx.update(gpui_kit::base::init);
        crate::bridge::loaded_hosts(cx, MockScenario::Showcase)
    }
    #[gpui_kit::test]
    fn standalone_sections(cx: &mut TestAppContext) {
        use crate::settings::{key_detail, keys, root_change};
        use gpui_kit::test::TestWindowExt;
        struct Section(Entity<Store>, Page);
        impl Render for Section {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let view = match self.1 {
                    Page::Security => section,
                    Page::Root => root_change::section,
                    Page::Keys => keys::section,
                    Page::Detail => key_detail::section,
                };
                view(&self.0, w, cx)
            }
        }
        let store = showcase(cx);
        let keys = store.read_with(cx, |s, _| s.core().keys());
        futures::executor::block_on(keys.reload()).unwrap();
        keys.select(keys.state().keys[0].id.clone());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.keys().selected.is_some()));
        for (page, id) in [
            (Page::Security, "security-lock-now"),
            (Page::Root, "keys-change-root"),
            (Page::Keys, "key-import"),
            (Page::Detail, "key-copy"),
        ] {
            let (_, cx) = cx.add_window_view(|_, _| Section(store.clone(), page));
            draw(cx);
            cx.update(|w, _| assert!(w.try_find(id).is_some(), "missing {id}"));
        }
        store.read_with(cx, |s, _| s.core().shutdown());
    }
    pub(crate) fn setup(cx: &mut TestAppContext, page: Page) -> (Entity<Store>, Entity<Vault>, &mut VisualTestContext) {
        let store = showcase(cx);
        cx.update(crate::ui::track);
        let (v, cx) = cx.add_window_view(|w, cx| Vault::new(store.clone(), page, w, cx));
        draw(cx);
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| !s.keys().busy && (page != Page::Keys || !s.keys().keys.is_empty()))
        });
        (store, v, cx)
    }
    pub(crate) fn submit(v: &Entity<Vault>, cx: &mut VisualTestContext, fill: impl FnOnce(&mut Vault, &mut Window, &mut App)) {
        cx.update(|w, cx| {
            v.update(cx, |s, cx| {
                fill(s, w, cx);
                s.submit(w, cx);
                if s.sheet == Some(Sheet::Import) {
                    assert!(s.file.is_none() && input_value(&s.passphrase, cx).is_empty());
                }
            })
        });
        wait_until(cx, |cx| v.read_with(cx, |s, _| !s.busy));
        draw(cx);
        v.read_with(cx, |s, _| assert_eq!(s.error, None));
    }
    #[gpui_kit::test]
    fn lock_listener_failure_is_visible(cx: &mut TestAppContext) {
        let (store, _, cx) = setup(cx, Page::Security);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.set_password(None, "test".into())).unwrap();
        futures::executor::block_on(core.settings().set_lock_on_sleep(true)).unwrap();
        futures::executor::block_on(core.settings().set_lock_idle_minutes(5)).unwrap();
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                s.boot().lock.password && s.settings().lock_on_sleep && s.settings().lock_idle_minutes == 5
            })
        });
        for failed in [true, false] {
            cx.update(|_, cx| {
                use crate::os::lock_triggers::{Trigger, report};
                report(&store, Trigger::Idle, failed, cx);
                report(&store, Trigger::ScreenLocked, failed, cx);
            });
            draw(cx);
            assert_eq!(cx.debug_bounds("ui-security-sleep-error").is_some(), failed);
            assert_eq!(cx.debug_bounds("ui-security-idle-error").is_some(), failed);
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn lock_setting_error_is_inline(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Security);
        v.update(cx, |s, cx| {
            s.lock_setting = Some("ui-security-idle");
            s.error = Some("failed".into());
            cx.notify()
        });
        draw(cx);
        assert!(cx.debug_bounds("ui-security-idle-error").is_some());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn escape_returns_focus_to_the_sheet_button(cx: &mut TestAppContext) {
        use crate::shot::{ShotPage, finish_frames, prepare, wait_ready};
        use gpui_kit::test::TestWindowExt;
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Showcase);
        cx.update(|w, cx| prepare(ShotPage::SettingsSecurity, shell, w, cx));
        wait_ready(cx);
        cx.update(|w, cx| w.click("security-password-set", cx));
        finish_frames(cx);
        cx.update(|w, _| {
            use gpui_kit::test::TestQueryExt;
            assert_eq!(w.find("security-password-set").focused(), Some(false));
            assert_eq!(w.find_by_label(&t("ui-lock-new-password")).focused(), Some(true))
        });
        cx.simulate_keystrokes("escape");
        finish_frames(cx);
        cx.update(|w, _| assert_eq!(w.find("security-password-set").focused(), Some(true)));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn the_editor_over_the_dialog_of_the_page_keeps_the_focus_and_gives_it_back(cx: &mut TestAppContext) {
        use crate::shot::{ShotPage, finish_frames, prepare, wait_ready};
        use gpui_kit::test::{TestQueryExt, TestWindowExt};
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Showcase);
        cx.update(|w, cx| prepare(ShotPage::SettingsSecurity, shell.clone(), w, cx));
        wait_ready(cx);
        cx.update(|w, cx| w.click("security-password-set", cx));
        finish_frames(cx);
        let behind = |cx: &mut VisualTestContext| cx.update(|w, _| w.find_by_label(&t("ui-lock-new-password")).focused());
        assert_eq!(behind(cx), Some(true));
        cx.dispatch_action(crate::shortcuts::OpenEditor::default());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
        finish_frames(cx);
        assert_eq!(behind(cx), Some(false));
        let root = cx.update(|w, cx| w.focused(cx)).unwrap();
        for _ in 0..40 {
            cx.simulate_keystrokes("tab");
            assert_eq!(behind(cx), Some(false));
        }
        cx.update(|w, cx| root.focus(w, cx));
        cx.simulate_keystrokes("escape");
        finish_frames(cx);
        assert!(shell.read_with(cx, |s, cx| s.sheet.is_none() && s.settings.read(cx).security_open(cx)));
        assert_eq!(behind(cx), Some(true));
        cx.simulate_keystrokes("escape");
        finish_frames(cx);
        cx.update(|w, _| assert_eq!(w.find("security-password-set").focused(), Some(true)));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn cancel_and_escape_play_the_exit(cx: &mut TestAppContext) {
        use crate::shot::{ShotPage, prepare, wait_ready};
        use gpui_kit::test::TestWindowExt;
        let (store, shell, cx) = crate::shell::tests::open(cx, MockScenario::Showcase);
        cx.update(|w, cx| prepare(ShotPage::SettingsSecurity, shell.clone(), w, cx));
        wait_ready(cx);
        let shown = |cx: &mut VisualTestContext| shell.read_with(cx, |s, cx| s.settings.read(cx).security_open(cx));
        for escape in [true, false] {
            cx.update(|w, cx| w.click("security-password-set", cx));
            crate::ui::assert_exit_plays(cx, shown, |cx| {
                if escape {
                    cx.simulate_keystrokes("escape")
                } else {
                    cx.update(|w, cx| w.click(gpui_kit::SharedString::from(t("ui-cancel")), cx))
                }
            });
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn security_password_set_change_remove(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Security);
        use gpui_kit::test::TestWindowExt;
        cx.update(|w, cx| {
            let m = &store.read(cx).theme().metrics;
            for id in ["security-password-set", "security-recovery-show", "security-lock-now"] {
                assert_eq!(w.find(id).bounds().size.height, px(m.h32));
            }
            assert_eq!(w.find(gpui_kit::SharedString::from(t("ui-security-idle"))).disabled(), Some(true));
        });
        for (sheet, current, new) in [(Sheet::Set, "", "first"), (Sheet::Change, "first", "second"), (Sheet::Remove, "second", "")] {
            submit(&v, cx, |s, w, cx| {
                s.sheet = Some(sheet);
                for (f, value) in [(&s.current, current), (&s.new_password, new), (&s.again, new)] {
                    fill_input(f, value, w, cx)
                }
            });
            assert_eq!(store.read_with(cx, |s, _| s.core().state().lock.password), sheet != Sheet::Remove);
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn the_password_stays_where_it_protects_the_key(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, _, cx) = setup(cx, Page::Security);
        let core = store.read_with(cx, |s, _| s.core().clone());
        for only in [false, true] {
            if only {
                core.mock_password_only();
            }
            futures::executor::block_on(core.set_password(only.then(|| "p".into()), "p".into())).unwrap();
            wait_until(cx, |cx| {
                store.read_with(cx, |s, _| s.boot().lock.password && s.boot().lock.password_only == only)
            });
            draw(cx);
            cx.update(|w, _| {
                assert!(w.try_find("security-password-change").is_some());
                assert_eq!(w.try_find("security-password-remove").is_none(), only);
            });
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn recovery_key_sheet_flow(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Security);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.set_password(None, "first".into())).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().lock.password));
        submit(&v, cx, |s, w, cx| {
            s.sheet = Some(Sheet::Recovery);
            fill_input(&s.current, "first", w, cx)
        });
        cx.simulate_keystrokes("enter enter");
        draw(cx);
        crate::shot::tab_to("vault-confirm", cx);
        crate::shot::press("enter", cx);
        assert!(!core.settings().state().recovery_saved);
        v.read_with(cx, |s, _| assert!(!s.busy && s.recovery.is_some()));
        v.read_with(cx, |s, _| {
            let recovery = s.recovery.as_ref().unwrap();
            let file = std::env::temp_dir().join(format!("rokan-recovery-{}.txt", std::process::id()));
            assert!(recovery.qr.is_some());
            assert_eq!(recovery.words.split_whitespace().count(), 24);
            crate::lock::recovery::save(&file, &recovery.words).unwrap();
            assert!(crate::lock::recovery::save(&file, "replacement").is_err());
            #[cfg(windows)]
            assert!(rokan_winsec::owner_only_dacl(&file).unwrap());
            let text = std::fs::read_to_string(&file).unwrap();
            std::fs::remove_file(file).unwrap();
            assert!(text == format!("{}\n", *recovery.words));
        });
        submit(&v, cx, |_, _, _| {});
        assert!(core.settings().state().recovery_saved);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn locking_closes_sheets_and_clears_secrets(cx: &mut TestAppContext) {
        let (store, v, cx) = setup(cx, Page::Security);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.set_password(None, "first".into())).unwrap();
        for sheet in [Sheet::Import, Sheet::Recovery, Sheet::Change] {
            if sheet == Sheet::Recovery {
                submit(&v, cx, |s, w, cx| {
                    s.sheet = Some(sheet);
                    fill_input(&s.current, "first", w, cx)
                });
            }
            cx.update(|w, cx| {
                v.update(cx, |s, cx| {
                    s.sheet = Some(sheet);
                    s.file = Some(("fixture".into(), rokan_app::app::Zeroizing::new("sample".into())));
                    for f in [&s.passphrase, &s.current, &s.new_password, &s.again] {
                        fill_input(f, "sample", w, cx)
                    }
                    cx.notify()
                })
            });
            draw(cx);
            futures::executor::block_on(core.lock());
            wait_until(cx, |cx| v.read_with(cx, |s, _| s.sheet.is_none()));
            v.read_with(cx, |s, cx| {
                assert!(s.file.is_none() && s.recovery.is_none());
                for f in [&s.passphrase, &s.current, &s.new_password, &s.again] {
                    assert!(input_value(f, cx).is_empty())
                }
            });
            futures::executor::block_on(core.unlock("first".into()));
            wait_until(cx, |cx| store.read_with(cx, |s, _| !s.boot().lock.locked));
        }
        shutdown(&store, cx);
    }
}
