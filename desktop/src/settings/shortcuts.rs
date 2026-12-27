//! Mirrors ShortcutsSection.swift. GPUI resolves bound keys before on_key_down, so
//! intercept those strokes only while the recorder owns focus. Both paths share validation.
use super::*;
use rokan_app::shortcuts::{
    Modifier, Shortcut, ShortcutCheck, ShortcutContext, ShortcutGroup, ShortcutKey, normalize_key, shortcut_label_id, shortcuts, unshifted_symbol,
};

pub(super) const SECTION: Section = Section {
    id: "settings-shortcuts",
    title: "ui-settings-shortcuts",
    view: SettingsView::shortcuts,
};
pub(super) struct Conflict {
    key: ShortcutKey,
    actions: Vec<ShortcutAction>,
}

fn display(key: &Shortcut) -> String {
    if key.key.is_empty() {
        t("ui-shortcut-none")
    } else {
        crate::shortcuts::display(key, std::env::consts::OS)
    }
}

fn normalize(stroke: &gpui_kit::Keystroke) -> ShortcutKey {
    let m = stroke.modifiers;
    let mut modifiers = vec![];
    if cfg!(target_os = "macos") && m.platform {
        modifiers.push(Modifier::Primary)
    }
    if m.control {
        modifiers.push(if cfg!(target_os = "macos") { Modifier::Control } else { Modifier::Primary })
    }
    if m.shift {
        modifiers.push(Modifier::Shift)
    }
    if m.alt {
        modifiers.push(Modifier::Alt)
    }
    if cfg!(target_os = "linux")
        && let Some(key) = unshifted_symbol(&stroke.key)
    {
        modifiers.push(Modifier::Shift);
        return normalize_key(key.into(), true, modifiers);
    }
    let key = match stroke.key.as_str() {
        "enter" => "Return",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "tab" => "Tab",
        "space" => "Space",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        s if s.starts_with('f') && s.len() > 1 => return normalize_key(s.to_uppercase(), true, modifiers),
        #[cfg(windows)]
        s if s.chars().count() == 1 && !s.starts_with(char::is_alphabetic) => return normalize_key(s.to_owned(), true, modifiers),
        s => return normalize_key(s.to_owned(), false, modifiers),
    };
    normalize_key(key.into(), true, modifiers)
}

impl SettingsView {
    pub(super) fn listed(&self, cx: &App) -> Vec<Shortcut> {
        let actions = self
            .store
            .read(cx)
            .shortcuts()
            .iter()
            .map(|s| s.action)
            .filter(|a| *a != ShortcutAction::NewConnection)
            .collect();
        self.model(cx).listed_shortcuts(actions, false)
    }
    pub(super) fn cancel_recording(&mut self) {
        self.recording = None;
        self.refusal = None;
        self.conflict = None;
    }
    pub(super) fn record(&mut self, action: ShortcutAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.shortcut_busy {
            return;
        }
        self.cancel_recording();
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let capture = focus.clone();
        let view = cx.weak_entity();
        let sub = cx.intercept_keystrokes(move |event, w, cx| {
            if capture.is_focused(w)
                && cx
                    .key_bindings()
                    .borrow()
                    .bindings()
                    .any(|b| b.match_keystrokes(std::slice::from_ref(&event.keystroke)).is_some())
            {
                let _ = view.update(cx, |s, cx| s.key_down(&event.keystroke, w, cx));
            }
        });
        let activation = cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active() {
                s.cancel_recording();
                cx.notify()
            }
        });
        self.recording = Some((action, focus, [sub, activation]));
        cx.notify();
    }

    fn key_down(&mut self, stroke: &gpui_kit::Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some((action, focus, _)) = &self.recording else { return };
        if !focus.is_focused(w) {
            return;
        }
        let action = *action;
        let bare = stroke.modifiers == Default::default();
        use rokan_app::shortcuts::{RecordKey, record_key};
        match record_key(&stroke.key, bare, self.conflict.is_some()) {
            RecordKey::Cancel => self.cancel_recording(),
            RecordKey::Ignore => return,
            RecordKey::Clear => self.save_key(
                action,
                ShortcutKey {
                    key: String::new(),
                    modifiers: vec![],
                },
                cx,
            ),
            RecordKey::Check => self.check_key(action, normalize(stroke), cx),
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn check_key(&mut self, action: ShortcutAction, key: ShortcutKey, cx: &mut Context<Self>) {
        #[cfg(windows)]
        crate::shortcuts::map_symbols(&self.model(cx), Some(&key.key), false, cx);
        let check = self.model(cx).check_shortcut(action, key.key.clone(), key.modifiers.clone());
        self.apply_key(action, key, check, cx)
    }
    fn apply_key(&mut self, action: ShortcutAction, key: ShortcutKey, check: ShortcutCheck, cx: &mut Context<Self>) {
        match check {
            ShortcutCheck::Allowed => self.save_key(action, key, cx),
            ShortcutCheck::Refused { reason } => self.refusal = Some(reason),
            ShortcutCheck::Conflict { actions } => self.conflict = Some(Conflict { key, actions }),
        }
        cx.notify();
    }
    fn save_key(&mut self, action: ShortcutAction, key: ShortcutKey, cx: &mut Context<Self>) {
        let model = self.model(cx);
        self.write_keys(Some(action), async move { model.set_shortcut(action, key.key, key.modifiers).await }, cx)
    }
    pub(super) fn reset_all(&mut self, cx: &mut Context<Self>) {
        let model = self.model(cx);
        self.write_keys(None, async move { model.reset_shortcuts().await }, cx)
    }
    fn shortcut_failure(&self, target: Option<ShortcutAction>) -> Option<&String> {
        self.shortcut_error.as_ref().filter(|(failed, _)| *failed == target).map(|(_, message)| message)
    }
    fn write_keys(&mut self, target: Option<ShortcutAction>, work: impl Future<Output = Result<(), AppError>> + 'static, cx: &mut Context<Self>) {
        if self.shortcut_busy {
            return;
        }
        self.cancel_recording();
        self.shortcut_busy = true;
        self.shortcut_error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |s, cx| {
                s.shortcut_busy = false;
                s.shortcut_error = result.err().map(|e| (target, e.to_string()));
                cx.notify()
            });
        })
        .detach();
    }
    fn shortcut_row(&self, key: &Shortcut, default: &Shortcut, cx: &Context<Self>) -> Div {
        let theme = self.theme(cx);
        let m = &theme.metrics;
        let action = key.action;
        let id = shortcut_label_id(action);
        let editing = self.recording.as_ref().is_some_and(|r| r.0 == action);
        let conflict = self.conflict.as_ref().filter(|_| editing);
        let error = self.shortcut_failure(Some(action));
        let mut notes = vec![];
        let mut color = TextTertiary;
        let keys = if let Some(conflict) = conflict {
            let mut proposed = key.clone();
            proposed.key = conflict.key.key.clone();
            proposed.modifiers = conflict.key.modifiers.clone();
            let keys = display(&proposed);
            let actions = conflict.actions.iter().map(|a| t(&shortcut_label_id(*a))).collect::<Vec<_>>().join(" / ");
            notes.push(label_args(
                "ui-shortcut-conflict".into(),
                HashMap::from([("key".into(), keys.clone()), ("actions".into(), actions)]),
            ));
            color = StatusWarn;
            keys
        } else if editing {
            if let Some(reason) = &self.refusal {
                notes.push(reason.clone());
                color = StatusAlert
            }
            notes.push(t("ui-shortcut-system"));
            t("ui-shortcut-recording")
        } else {
            if key.group == ShortcutGroup::Zoom && key.context == ShortcutContext::Terminal {
                notes.push(t("ui-shortcut-focused"))
            }
            if key != default {
                notes.push(label_args("ui-shortcut-default".into(), HashMap::from([("key".into(), display(default))])))
            }
            display(key)
        };
        let recorder = ui::control(("shortcut", action as usize), format!("{} {keys}", t(&id)), theme)
            .disabled(self.shortcut_busy)
            .rounded(px(m.radius))
            .h(px(m.h24))
            .px(px(m.spacing[1]))
            .when(editing || !key.key.is_empty(), |b| b.bg(theme.color(Control)))
            .when(editing, |b| b.border(px(m.accent_line)).border_color(theme.color(ButtonPrimary)))
            .child(keys)
            .on_click(cx.listener(move |s, _, w, cx| s.record(action, w, cx)));
        let mut buttons = div()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .child(ui::pressed(recorder, ("shortcut", action as usize), m.h24, theme));
        if conflict.is_some() {
            buttons = buttons
                .child(
                    ui::button(t("ui-cancel"), ButtonKind::Text, ControlSize::Regular)
                        .id("shortcut-cancel")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.cancel_recording();
                            cx.notify()
                        }))
                        .build(theme),
                )
                .child(
                    ui::button(t("ui-shortcut-replace"), ButtonKind::Secondary, ControlSize::Regular)
                        .id("shortcut-replace")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(conflict) = s.conflict.take() {
                                s.save_key(action, conflict.key, cx)
                            }
                        }))
                        .build(theme),
                )
        } else if key != default {
            let default = default.clone();
            buttons = buttons.child(self.icon_action(
                ("shortcut-reset", action as usize).into(),
                format!("{} · {}", t("ui-shortcut-reset"), t(&id)),
                Glyph::ArrowCounterClockwise,
                self.shortcut_busy,
                cx,
                move |s, _, w, cx| {
                    s.record(action, w, cx);
                    let key = ShortcutKey {
                        key: default.key.clone(),
                        modifiers: default.modifiers.clone(),
                    };
                    let check = s.model(cx).check_shortcut_reset(action);
                    s.apply_key(action, key, check, cx)
                },
            ));
        } else {
            buttons = buttons.child(div().w(px(m.h24)))
        }
        self.anchored(&id)
            .flex()
            .items_center()
            .min_h(px(if notes.is_empty() && error.is_none() { m.h40 } else { m.h56 }))
            .px(px(m.spacing[3]))
            .py(px(m.spacing[0]))
            .gap(px(m.spacing[1]))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[0]))
                    .child(div().font_weight(ui::MEDIUM).text_color(theme.color(TextEmphasis)).child(t(&id)))
                    .children(
                        notes
                            .into_iter()
                            .map(|n| div().text_size(px(m.caption)).text_color(theme.color(color)).child(n)),
                    )
                    .when_some(error, |d, e| {
                        d.child(ui::error_text_small(format!("{id}-error"), e.clone(), theme).debug_selector(|| "shortcut-error".into()))
                    }),
            )
            .child(buttons)
    }
    fn shortcuts(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = self.theme(cx);
        let defaults = shortcuts();
        let keys = self.listed(cx);
        let changed = rokan_app::shortcuts::shortcuts_changed(self.store.read(cx).shortcuts(), &defaults);
        let button = ui::button(t("ui-shortcut-reset-all"), ButtonKind::Secondary, ControlSize::Regular)
            .id("shortcut-reset-all")
            .disabled(self.shortcut_busy || !changed)
            .on_click(cx.listener(|s, _, _, cx| s.reset_all(cx)))
            .build(theme);
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(theme.metrics.spacing[5]))
            .child(self.header(cx).child(button))
            .when_some(self.shortcut_failure(None), |d, msg| {
                d.child(ui::error_text("shortcut-error", msg.clone(), theme))
            });
        if let Some((_, focus, _)) = &self.recording {
            page = page.track_focus(focus).on_key_down(cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| {
                if !e.is_held {
                    s.key_down(&e.keystroke, w, cx)
                }
            }));
        }
        for (group, title) in rokan_app::shortcuts::SHORTCUT_SECTIONS {
            let rows = keys
                .iter()
                .filter(|k| k.group == group)
                .filter_map(|key| defaults.iter().find(|d| d.action == key.action).map(|d| self.shortcut_row(key, d, cx)));
            page = page.child(self.group(title, rows, w, cx));
        }
        page
    }
}

#[cfg(target_os = "linux")]
#[test]
fn recorded_symbols_keep_their_shift() {
    for (typed, key, modifiers) in [
        ("ctrl-}", "]", vec![Modifier::Primary, Modifier::Shift]),
        ("ctrl-alt-+", "=", vec![Modifier::Primary, Modifier::Shift, Modifier::Alt]),
        ("ctrl-]", "]", vec![Modifier::Primary]),
    ] {
        let recorded = normalize(&gpui_kit::Keystroke::parse(typed).unwrap());
        assert_eq!(recorded, normalize_key(key.into(), true, modifiers));
    }
}
