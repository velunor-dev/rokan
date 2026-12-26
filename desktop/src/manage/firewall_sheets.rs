//! Mirrors FirewallSheets.swift.
use super::*;
use crate::overview::arg;
use base::input::{InputAccessibility, InputEvent, InputState};
use ui::{ButtonKind, ControlSize};
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if m.firewall.editor.is_some() {
        keys.push(SheetKey::Rule)
    }
    if let Some(sheet @ SecuritySheet::Policy) = &m.firewall.guard.sheet {
        keys.push(SheetKey::Security(sheet.clone()))
    }
    if let Some(q) = &m.firewall.guard.question {
        keys.push(SheetKey::FirewallQuestion(q.ticket))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let m = store.read(cx);
    let mode = match key {
        SheetKey::FirewallQuestion(ticket) => {
            let q = m.firewall.guard.question.clone().filter(|q| q.ticket == *ticket)?;
            return Some(
                cx.new(|_| Question {
                    store: store.clone(),
                    q,
                    allow: true,
                    life: Default::default(),
                })
                .into(),
            );
        }
        SheetKey::Rule => Mode::Rule(m.firewall.editor.clone()?),
        SheetKey::Security(SecuritySheet::Policy) => Mode::Policy(None),
        _ => return None,
    };
    Some(cx.new(|cx| Editor::new(store.clone(), mode, w, cx)).into())
}
struct Question {
    store: Entity<ManageStore>,
    q: FirewallQuestion,
    allow: bool,
    life: ui::SheetLife,
}
impl Render for Question {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let q = &self.q;
        let owner = self.store.clone();
        let ticket = q.ticket;
        let mut dialog = ui::confirm_dialog(q.text.title.clone(), q.text.message.clone(), q.text.action.clone(), q.danger);
        let detail = div().mt(px(theme.metrics.spacing[2]));
        if matches!(q.change, FirewallChange::Enable { .. })
            && let Some(port) = owner.read(cx).firewall.view.as_ref().and_then(|fw| fw.allow_port)
        {
            let view = cx.entity();
            dialog = dialog.detail(
                detail.flex().justify_start().child(
                    ui::labeled_checkbox(
                        arg("ui-fw-allow-ssh", "port", port.to_string()),
                        self.allow,
                        false,
                        ui::ButtonState::Normal,
                        theme,
                    )
                    .on_change(move |v, _, _, cx| {
                        view.update(cx, |s, cx| {
                            s.allow = v == base::CheckboxState::Checked;
                            cx.notify()
                        })
                    }),
                ),
            )
        } else if let Some(warning) = &q.warning {
            dialog = dialog.detail(
                detail
                    .debug_selector(|| "fw-warning".into())
                    .flex()
                    .gap(px(theme.metrics.spacing[1]))
                    .text_color(theme.color(StatusWarn))
                    .child(icon(Glyph::Warning, px(theme.metrics.icon), theme.color(StatusWarn)))
                    .child(warning.clone()),
            )
        }
        let allow = self.allow;
        dialog
            .life(self.life)
            .on_exit(cx.listener(|s, _, _, cx| {
                s.store.read(cx).model.answer_firewall(s.q.ticket, false, false);
            }))
            .build(
                theme,
                cx.listener(move |s, yes: &bool, _, cx| {
                    if s.life.closing() {
                        return;
                    }
                    if !yes {
                        s.life.close(cx);
                        return;
                    }
                    owner.update(cx, |m, cx| m.started(m.model.answer_firewall(ticket, true, allow), cx))
                }),
            )
    }
}
pub(super) type Input = Entity<InputState>;
pub(super) fn input<V: 'static>(key: &str, hint: &str, value: &str, w: &mut Window, cx: &mut Context<V>) -> Input {
    let field = ui::input_state(t(key), if hint.is_empty() { String::new() } else { t(hint) }, false, w, cx);
    if !value.is_empty() {
        ui::fill_input(&field, value.to_owned(), w, cx)
    }
    cx.subscribe(&field, |_, _, ev: &InputEvent, cx| {
        if matches!(ev, InputEvent::Change) {
            cx.notify()
        }
    })
    .detach();
    field
}
pub(super) fn field(i: &Input, key: &str, error: Option<String>, theme: &Theme) -> Div {
    let mut f = ui::text_input(i, theme).mono(key != "ui-editor-notes");
    if let Some(e) = error {
        f = f.error(e)
    }
    ui::vstack(theme.metrics.spacing[0])
        .min_w_0()
        .child(caption(key, theme).text_color(theme.color(TextSecondary)))
        .child(f.build())
}
pub(super) fn caption(key: &str, theme: &Theme) -> Div {
    div().text_size(px(theme.metrics.caption)).text_color(theme.color(TextTertiary)).child(t(key))
}
enum Mode {
    Rule(RuleDraft),
    Policy(Option<FirewallChange>),
}
pub(super) struct Editor {
    store: Entity<ManageStore>,
    mode: Mode,
    life: ui::SheetLife,
    pub(super) ports: Input,
    pub(super) source: Input,
    pub(super) extra: Input,
}
fn source_hint(direction: Direction) -> &'static str {
    if direction == Direction::Out { "ui-fw-any" } else { "ui-fw-source-empty" }
}
impl Editor {
    fn new(store: Entity<ManageStore>, mode: Mode, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let rule = match &mode {
            Mode::Rule(d) => Some(d),
            Mode::Policy(_) => None,
        };
        let direction = rule.map_or(Direction::In, |d| d.direction);
        let value = |text: fn(&RuleDraft) -> &String| rule.map_or("", |d| text(d));
        let label = if direction == Direction::Out { "ui-sec-target" } else { "ui-fw-source" };
        let ports = input("ui-editor-port", "ui-fw-port-empty", value(|d| &d.ports), w, cx);
        let source = input(label, source_hint(direction), value(|d| &d.source), w, cx);
        let extra = input("ui-editor-notes", "ui-fw-optional", value(|d| &d.comment), w, cx);
        Self {
            store,
            mode,
            life: Default::default(),
            ports,
            source,
            extra,
        }
    }
    fn rule(&self, d: &RuleDraft, cx: &App) -> RuleCheck {
        let mut draft = d.clone();
        draft.ports = ui::input_value(&self.ports, cx).to_string();
        draft.source = ui::input_value(&self.source, cx).to_string();
        draft.comment = ui::input_value(&self.extra, cx).to_string();
        check_rule(draft, d.action)
    }
    fn submit(&mut self, yes: bool, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        if !yes {
            self.life.close(cx);
            return;
        }
        let m = self.store.read(cx);
        let Some(fw) = &m.firewall.view else { return };
        if m.refused(ManageAction::Firewall) || !fw.can_edit_rules {
            return;
        }
        match &self.mode {
            Mode::Rule(d) => {
                let check = self.rule(d, cx);
                if check.change.is_none() {
                    return;
                }
                self.store.update(cx, |s, cx| {
                    s.firewall.editor = None;
                    s.started(s.model.submit_rule(check.draft), cx)
                })
            }

            Mode::Policy(change) => {
                if let Some(c) = change {
                    m.model.request_firewall(c.clone())
                }
            }
        }
    }
}
impl Render for Editor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let Some(fw) = self.store.read(cx).firewall.view.as_ref() else {
            return div().into_any_element();
        };
        let ufw = fw.kind == Some(FirewallKind::Ufw);
        let outbound = fw.outbound;
        let disabled = self.store.read(cx).refused(ManageAction::Firewall) || !fw.can_edit_rules;
        let mut body = div().flex().flex_col().gap(px(root.read(cx).theme().metrics.spacing[3]));
        let (title, action, valid) = match &self.mode {
            Mode::Rule(d) => {
                let check = self.rule(d, cx);
                let out = d.direction == Direction::Out;
                let action = check.actions.iter().position(|v| *v == d.action).unwrap_or_default();
                let idx = match d.proto {
                    Some(RuleProtocol::Tcp) => 0,
                    Some(RuleProtocol::Udp) => 1,
                    None => 2,
                };
                let theme = root.read(cx).theme();
                let cap = |key| caption(key, theme);
                let row = || div().flex().items_start().gap(px(theme.metrics.spacing[2]));
                let choices = check
                    .actions
                    .iter()
                    .map(|a| {
                        let mut c = ui::Choice::new(rule_action_title(*a));
                        let help = rule_action_help(*a);
                        c.spoken = Some(format!("{} · {help}", c.title));
                        c.help = Some(help);
                        c
                    })
                    .collect();
                let actions = check.actions;
                body = body
                    .child(
                        ui::vstack(theme.metrics.spacing[0])
                            .child(cap("ui-sec-direction"))
                            .child(
                                ui::tooltip(
                                    "fw-direction-tip",
                                    t("ui-tip-fw-direction"),
                                    ui::seg_control(
                                        "fw-direction",
                                        vec![
                                            ui::Choice::new(t("manage-firewall-in")),
                                            ui::Choice::new(t("manage-firewall-out")).disabled(!outbound),
                                        ],
                                        out as usize,
                                        ControlSize::Regular,
                                        theme,
                                        cx.listener(|s, i: &usize, w, cx| {
                                            if let Mode::Rule(d) = &mut s.mode {
                                                d.direction = if *i == 0 { Direction::In } else { Direction::Out };
                                                *d = check_rule(d.clone(), d.action).draft;
                                                s.source.update(cx, |input, cx| {
                                                    let label = if d.direction == Direction::Out { "ui-sec-target" } else { "ui-fw-source" };
                                                    input.set_accessibility(
                                                        InputAccessibility::new(Some(gpui_kit::Role::TextInput))
                                                            .with_label(Some(t(label).into()))
                                                            .with_value_exposed(true),
                                                    );
                                                    input.set_placeholder(t(source_hint(d.direction)), w, cx)
                                                });
                                                cx.notify()
                                            }
                                        }),
                                    )
                                    .debug_selector(|| "fw-direction-group".into()),
                                    theme,
                                )
                                .self_start(),
                            )
                            .when(!outbound, |e| e.child(cap("ui-sec-unsupported")))
                            .when(out && !ufw, |e| e.child(cap("ui-sec-reload")))
                            .child(cap("ui-fw-action"))
                            .child(
                                ui::seg_control(
                                    "fw-action",
                                    choices,
                                    action,
                                    ControlSize::Regular,
                                    theme,
                                    cx.listener(move |s, i: &usize, _, cx| {
                                        if let Mode::Rule(d) = &mut s.mode {
                                            let previous = d.action;
                                            d.action = actions[*i];
                                            *d = check_rule(d.clone(), previous).draft;
                                            cx.notify()
                                        }
                                    }),
                                )
                                .self_start(),
                            ),
                    )
                    .child(
                        row()
                            .child(
                                ui::vstack(theme.metrics.spacing[0])
                                    .flex_1()
                                    .child(field(&self.ports, "ui-editor-port", check.port_error.clone(), theme))
                                    .when(check.port_error.is_none(), |e| e.child(cap("ui-fw-port-hint"))),
                            )
                            .child(
                                ui::vstack(theme.metrics.spacing[0]).child(cap("ui-transfers-protocol")).child(
                                    ui::seg_control(
                                        "fw-proto",
                                        vec![ui::Choice::new("TCP"), ui::Choice::new("UDP"), ui::Choice::new(t("ui-manage-all"))],
                                        idx,
                                        ControlSize::Regular,
                                        theme,
                                        cx.listener(|s, i: &usize, _, cx| {
                                            if let Mode::Rule(d) = &mut s.mode {
                                                d.proto = [Some(RuleProtocol::Tcp), Some(RuleProtocol::Udp), None][*i];
                                                cx.notify()
                                            }
                                        }),
                                    )
                                    .self_start(),
                                ),
                            ),
                    )
                    .child(
                        ui::vstack(theme.metrics.spacing[0])
                            .child(field(
                                &self.source,
                                if out { "ui-sec-target" } else { "ui-fw-source" },
                                check.source_error.clone(),
                                theme,
                            ))
                            .when(check.source_error.is_none(), |e| {
                                e.child(cap(if out { "ui-sec-range" } else { "ui-fw-source-hint" }))
                            }),
                    );
                let adding = d.old.is_none();
                if check.position {
                    body = body
                        .child(
                            ui::vstack(theme.metrics.spacing[0])
                                .child(cap("ui-fw-position"))
                                .child(
                                    ui::seg_control(
                                        "fw-position",
                                        vec![ui::Choice::new(t("ui-fw-first")), ui::Choice::new(t("ui-fw-last"))],
                                        (!d.first) as usize,
                                        ControlSize::Regular,
                                        theme,
                                        cx.listener(|s, i: &usize, _, cx| {
                                            if let Mode::Rule(d) = &mut s.mode {
                                                d.first = *i == 0;
                                                cx.notify()
                                            }
                                        }),
                                    )
                                    .self_start(),
                                )
                                .child(cap(if adding { "ui-fw-position-hint" } else { "ui-fw-edit-hint" })),
                        )
                        .child(field(&self.extra, "ui-editor-notes", check.comment_error, theme))
                }
                (
                    if adding { "manage-firewall-add" } else { "manage-firewall-replace" },
                    if adding { "ui-fw-add" } else { "ui-save" },
                    check.change.is_some(),
                )
            }
            Mode::Policy(change) => {
                let differs = fw.notes.contains(&FirewallNote::RuntimeDiffers);
                for PolicyRow {
                    direction,
                    title,
                    current,
                    choices,
                } in policy_rows(fw)
                {
                    let selected = match change {
                        Some(FirewallChange::Policy { direction: changed, action }) if *changed == direction => Some(*action),
                        _ => current,
                    };
                    let index = choices.iter().position(|c| Some(c.action) == selected).unwrap_or_default();
                    let actions: Vec<_> = choices.iter().map(|c| c.action).collect();
                    let theme = root.read(cx).theme();
                    body = body.child(
                        ui::vstack(theme.metrics.spacing[0]).child(title).child(
                            ui::seg_control(
                                if direction == Direction::In { "policy-in" } else { "policy-out" },
                                choices.into_iter().map(|c| ui::Choice::new(c.title)).collect(),
                                index,
                                ControlSize::Regular,
                                theme,
                                cx.listener(move |s, i: &usize, _, cx| {
                                    let action = actions[*i];
                                    s.mode = Mode::Policy((Some(action) != current).then_some(FirewallChange::Policy { direction, action }));
                                    cx.notify()
                                }),
                            )
                            .self_start(),
                        ),
                    )
                }
                let theme = root.read(cx).theme();
                body = if ufw {
                    body.child(t("ui-sec-dns"))
                } else {
                    let b = ui::panel_banner(t("ui-sec-reload"), theme);
                    body.child(if differs { b.alert() } else { b })
                };
                ("ui-sec-policy", "ui-sec-apply", change.is_some())
            }
        };
        let theme = root.read(cx).theme();
        let rule = matches!(self.mode, Mode::Rule(_));
        let actions = ui::actions_row(theme)
            .when(rule, |e| e.child(caption("ui-fw-verify-hint", theme)))
            .child(div().flex_1())
            .child(
                ui::button(t("ui-cancel"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("fw-cancel")
                    .on_click(cx.listener(|s, _, _, cx| s.submit(false, cx)))
                    .build(theme),
            )
            .child(
                ui::button(t(action), ButtonKind::Primary, ControlSize::Regular)
                    .id("fw-submit")
                    .disabled(!valid || disabled)
                    .on_click(cx.listener(|s, _, _, cx| s.submit(true, cx)))
                    .build(theme),
            );
        ui::form_dialog(t(title), None, body, actions, theme, cx.listener(|s, yes: &bool, _, cx| s.submit(*yes, cx)))
            .width(if rule { ui::FORM_SMALL } else { ui::FORM_COMPACT } * theme.metrics.scale)
            .life(self.life)
            .on_exit(cx.listener(|s, _, _, cx| {
                s.store.update(cx, |m, cx| {
                    if matches!(s.mode, Mode::Rule(_)) {
                        m.firewall.editor = None;
                        cx.notify()
                    } else {
                        m.model.set_security_sheet(None)
                    }
                })
            }))
            .into_any_element()
    }
}
