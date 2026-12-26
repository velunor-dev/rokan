//! Mirrors SecuritySheets.swift. Only authentication switches are edited here.
//! No password or private key material enters the UI.
use super::*;
use crate::overview::arg;
use SecuritySheet::{Allow, Ban, ClosePort, Diagnostic, Epel, Jail, Logins, Policy, Remove, Report, Ssh};
use firewall_sheets::{Input, caption, field, input};
use gpui_kit::SharedString;
use rokan_app::format::count;
use ui::{ButtonKind, ButtonState, ControlSize};

pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some(sheet) = &m.firewall.guard.sheet
        && *sheet != Policy
    {
        keys.push(SheetKey::Security(sheet.clone()))
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let SheetKey::Security(sheet) = key else { return None };
    if *sheet == Policy {
        return None;
    }
    let sheet = sheet.clone();
    Some(
        cx.new(|cx| {
            let draft = match &sheet {
                Ssh { initial } => Draft::Ssh {
                    ports: input(
                        "ui-editor-port",
                        "",
                        &initial.ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", "),
                        w,
                        cx,
                    ),
                    password: initial.password,
                    key: initial.pubkey,
                    root: initial.root,
                },
                Ban { .. } | Allow => {
                    let address = if let Ban { address } = &sheet { address.as_str() } else { "" };
                    let field = input("ui-sec-range", "", address, w, cx);
                    cx.subscribe(&field, |s: &mut Dialog, _, ev: &base::input::InputEvent, cx| {
                        if matches!(ev, base::input::InputEvent::Change) {
                            if let Draft::Address { check, .. } = &mut s.draft {
                                *check = None;
                                cx.notify();
                            }
                            s.store.update(cx, |s, cx| {
                                if s.issue().is_some() {
                                    s.local_issue = None;
                                    s.model.dismiss_issue();
                                    s.sync(s.model.state(), cx);
                                    cx.notify()
                                }
                            })
                        }
                    })
                    .detach();
                    Draft::Address { field, hours: 1, check: None }
                }
                Jail { rule } => {
                    let settings = rule.settings.unwrap();
                    Draft::Jail {
                        attempts: input("ui-sec-attempts", "", &settings.maxretry.to_string(), w, cx),
                        settings,
                    }
                }
                ClosePort => Draft::Close {
                    remove: true,
                    available: store.read(cx).model.close_old(true).is_some_and(|c| !c.close.is_empty()),
                },
                _ => Draft::None,
            };
            Dialog {
                store: store.clone(),
                sheet,
                draft,
                scroll: Default::default(),
                life: Default::default(),
            }
        })
        .into(),
    )
}
enum Draft {
    None,
    Ssh {
        ports: Input,
        password: bool,
        key: bool,
        root: RootLogin,
    },
    Address {
        field: Input,
        hours: u8,
        check: Option<(u64, AddressCheck)>,
    },
    Jail {
        attempts: Input,
        settings: SiteBan,
    },
    Close {
        remove: bool,
        available: bool,
    },
}
struct Dialog {
    store: Entity<ManageStore>,
    sheet: SecuritySheet,
    draft: Draft,
    scroll: gpui_kit::ScrollHandle,
    life: ui::SheetLife,
}
fn ssh_check(draft: &Draft, m: &ManageStore, cx: &App) -> Option<SshCheck> {
    let Draft::Ssh { ports, password, key, root } = draft else { return None };
    let p = &m.security.pane;
    Some(check_ssh(
        SshDraft {
            ports: ui::input_value(ports, cx).to_string(),
            password: *password,
            pubkey: *key,
            root: *root,
        },
        p.state.as_ref()?.ssh.as_ref()?.effective.clone(),
        p.link.clone()?,
        m.firewall.view.as_ref().is_some_and(|f| f.enabled),
    ))
}
impl Dialog {
    fn blocked(&self, m: &ManageStore) -> bool {
        m.refused(match self.sheet {
            Ssh { .. } | ClosePort => ManageAction::Ssh,
            Epel => ManageAction::Package {
                package: Package::Fail2ban { epel: true },
            },
            _ => ManageAction::Security,
        })
    }
    fn reply(&mut self, yes: bool, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        if !yes || matches!(self.sheet, Logins | Report { .. } | Diagnostic { .. }) {
            self.life.close(cx);
            return;
        }
        self.apply(yes, cx)
    }
    fn apply(&self, yes: bool, cx: &mut App) {
        let m = self.store.read(cx);
        let model = m.model.clone();
        if model.guard_state().sheet.as_ref() != Some(&self.sheet) {
            return;
        }
        if !yes {
            model.set_security_sheet(None);
            self.store.update(cx, |s, cx| s.update(cx));
            return;
        }
        if self.blocked(m) {
            return;
        }
        let work = match (&self.sheet, &self.draft) {
            (Epel, _) => {
                model.set_security_sheet(None);
                model.request_package(Package::Fail2ban { epel: true }, PackageAction::Install)
            }
            (Remove { address }, _) => model.remove_allow(address.clone()),
            (ClosePort, Draft::Close { remove, available }) => {
                let Some(change) = model.close_old(*remove && *available) else { return };
                model.apply_ssh(change)
            }
            (Ssh { .. }, draft) => {
                let Some(SshCheck {
                    change: Some(change),
                    problem: None,
                }) = ssh_check(draft, m, cx)
                else {
                    return;
                };
                model.apply_ssh(change)
            }
            (Ban { .. } | Allow, Draft::Address { field, hours, .. }) => {
                let ban = matches!(self.sheet, Ban { .. });
                let AddressCheck { address, valid, .. } = model.check_address(ui::input_value(field, cx).to_string(), ban);
                if !valid {
                    return;
                }
                if ban { model.ban_address(address, *hours) } else { model.add_allow(address) }
            }
            (Jail { rule }, Draft::Jail { attempts, settings }) => {
                let Ok(maxretry) = ui::input_value(attempts, cx).parse::<u32>() else { return };
                if maxretry == 0 {
                    return;
                }
                model.edit_jail(rule.clone(), SiteBan { maxretry, ..*settings }, rule.enabled)
            }
            _ => return,
        };
        self.store.update(cx, |m, cx| m.started(work, cx))
    }
}
pub(super) fn duration(seconds: u32, window: bool, disabled: bool, theme: &Theme, change: impl Fn(&u32, &mut Window, &mut App) + 'static) -> Div {
    let key = if window { "ui-sec-window" } else { "ui-sec-duration" };
    let values = ban_durations(seconds);
    let selected = values.iter().position(|v| v.seconds == seconds).unwrap();
    let choices = values.iter().map(|v| ui::Choice::new(v.title.clone()).disabled(disabled)).collect();
    ui::vstack(theme.metrics.spacing[0])
        .flex_none()
        .items_start()
        .text_size(px(theme.metrics.body))
        .text_color(theme.color(Text))
        .child(t(key))
        .child(ui::dropdown(t(key), choices, selected, theme, move |i, w, cx| {
            change(&values[*i].seconds, w, cx)
        }))
}
impl Render for Dialog {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = sheet::root(w, cx).unwrap().read(cx).store.clone();
        let selected = match &self.draft {
            Draft::Address { hours, .. } => usize::from(*hours == 24),
            Draft::Jail { .. } => 0,
            Draft::Ssh { root, .. } => match root {
                RootLogin::Yes => 0,
                RootLogin::ProhibitPassword => 1,
                RootLogin::No => 2,
            },
            _ => 0,
        };
        let theme = root.read(cx).theme();
        let m = self.store.read(cx);
        let metrics = &theme.metrics;
        if m.firewall.guard.sheet.as_ref() != Some(&self.sheet) {
            return div().into_any_element();
        }
        if let Draft::Address { field, check, .. } = &mut self.draft
            && check.as_ref().is_none_or(|(version, _)| *version != m.snapshot.security_version)
        {
            let result = m.model.check_address(ui::input_value(field, cx).to_string(), matches!(self.sheet, Ban { .. }));
            *check = Some((m.snapshot.security_version, result));
        }
        let mut body = ui::vstack(metrics.spacing[3]);
        let mut valid = true;
        let mut cancel = "ui-cancel";
        let mut submit = t("ui-sec-apply");
        let mut footer = None;
        let mut title = t("manage-ssh-settings");
        let mut width = ui::FORM_COMPACT;
        let close = matches!(self.sheet, Logins | Diagnostic { .. } | Report { .. });
        match (&self.sheet, &self.draft) {
            (Epel | Remove { .. }, _) => {
                let Some(text) = m.model.security_confirmation() else {
                    return div().into_any_element();
                };
                return ui::confirm_dialog(text.title, text.message, text.action, self.sheet != Epel)
                    .life(self.life)
                    .on_exit(cx.listener(|s, _, _, cx| s.apply(false, cx)))
                    .build(theme, cx.listener(|s, yes: &bool, _, cx| s.reply(*yes, cx)))
                    .into_any_element();
            }
            (Ssh { .. }, Draft::Ssh { ports, password, key, root }) => {
                let Some(check) = ssh_check(&self.draft, m, cx) else {
                    return div().into_any_element();
                };
                valid = check.change.is_some() && check.problem.is_none();
                body = body.child(
                    ui::vstack(theme.metrics.spacing[0])
                        .child(field(ports, "ui-editor-port", check.change.is_none().then(|| t("ui-sec-port-error")), theme))
                        .child(caption("ui-sec-port-note", theme)),
                );
                for (is_key, label, on) in [(false, "ui-sec-password", *password), (true, "ui-sec-key", *key)] {
                    let view = cx.entity();
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex().flex_col().flex_1().child(t(label)).when(!is_key, |d| {
                                d.child(ui::tooltip("ssh-kbd", t("ui-tip-kbd"), caption("ui-sec-kbd", theme), theme))
                            }))
                            .child(ui::toggle(t(label), on, ButtonState::Normal, theme).on_change(move |v, _, _, cx| {
                                view.update(cx, |s, cx| {
                                    if let Draft::Ssh { password, key, .. } = &mut s.draft {
                                        if is_key {
                                            *key = v
                                        } else {
                                            *password = v
                                        }
                                        cx.notify()
                                    }
                                })
                            })),
                    )
                }
                let roots = [RootLogin::Yes, RootLogin::ProhibitPassword, RootLogin::No];
                body = body.child(
                    ui::vstack(theme.metrics.spacing[0]).child(t("ui-sec-root")).child(
                        ui::seg_control(
                            "sec-root",
                            roots
                                .map(|r| {
                                    let mut choice = ui::Choice::new(root_login_title(r));
                                    if r == RootLogin::ProhibitPassword {
                                        choice.help = Some(t("ui-tip-root-keys"));
                                    }
                                    choice
                                })
                                .into(),
                            selected,
                            ControlSize::Regular,
                            theme,
                            cx.listener(move |s, i: &usize, _, cx| {
                                if let Draft::Ssh { root, .. } = &mut s.draft {
                                    *root = roots[*i];
                                    cx.notify()
                                }
                            }),
                        )
                        .self_start(),
                    ),
                );
                if let Some(message) = check.problem {
                    body = body.child(ui::alert_text("security-sheet-error", message, theme))
                } else if !password
                    || !key
                    || m.security
                        .pane
                        .state
                        .as_ref()
                        .and_then(|s| s.ssh.as_ref())
                        .is_some_and(|s| s.effective.root != *root)
                {
                    body = body.child(caption("ui-sec-ssh-changes", theme).text_color(theme.color(StatusWarn)))
                }
                footer = Some("ui-fw-verify-hint")
            }
            (ClosePort, Draft::Close { remove, available }) => {
                let Some(pair) = &m.security.pane.migration else {
                    return div().into_any_element();
                };
                body = body.child(
                    ui::panel_banner(arg("ui-sec-ready", "port", pair.new.to_string()), theme)
                        .detail(arg("ui-sec-old", "port", pair.old.to_string()))
                        .symbol(Glyph::Check),
                );
                if *available {
                    let view = cx.entity();
                    body = body.child(
                        div().flex().self_start().child(
                            ui::labeled_checkbox(
                                arg("ui-sec-remove-rule", "port", pair.old.to_string()),
                                *remove,
                                false,
                                ButtonState::Normal,
                                theme,
                            )
                            .on_change(move |v, _, _, cx| {
                                view.update(cx, |s, cx| {
                                    if let Draft::Close { remove, .. } = &mut s.draft {
                                        *remove = v == base::CheckboxState::Checked;
                                    }
                                    cx.notify()
                                })
                            }),
                        ),
                    )
                }
                cancel = "ui-sec-later";
                submit = arg("ui-sec-close-old", "port", pair.old.to_string())
            }
            (Report { title: message, hint: detail } | Diagnostic { title: message, detail, .. }, _) => {
                body = body.child(ui::panel_banner(message.clone(), theme).alert());
                if matches!(self.sheet, Report { .. }) {
                    body = body.child(detail.clone())
                } else if matches!(self.sheet, Diagnostic { overridden: true, .. }) {
                    body = body
                        .child(t("ui-sec-overridden"))
                        .child(ui::panel_output("ssh-output", detail.clone(), &self.scroll, theme))
                } else {
                    body = body.child(ui::diagnostic("ssh-diagnostic", detail.clone(), theme))
                }
            }
            (Logins, _) => {
                title = t("ui-sec-logins");
                footer = Some("ui-sec-journal");
                body = login_dialog(m, theme)
            }
            (
                Ban { .. } | Allow,
                Draft::Address {
                    field: i,
                    check: Some((_, check)),
                    ..
                },
            ) => {
                let ban = matches!(self.sheet, Ban { .. });
                let failure = m.issue().filter(|e| !e.action.is_empty());
                let problem = check.problem.clone().or_else(|| failure.map(|e| e.message.clone()));
                valid = check.valid;
                title = t(if ban { "ui-sec-manual" } else { "ui-sec-allow" });
                submit = t(if ban { "ui-sec-ban" } else { "ui-fw-add" });
                body = body.child(field(i, "ui-sec-range", problem, theme));
                if ban {
                    body = body
                        .child(t("ui-sec-ban-duration"))
                        .child(
                            ui::seg_control(
                                "sec-hours",
                                [3600, 86400].map(|v| ui::Choice::new(security_duration(v))).into(),
                                selected,
                                ControlSize::Regular,
                                theme,
                                cx.listener(|s, i: &usize, _, cx| {
                                    if let Draft::Address { hours, .. } = &mut s.draft {
                                        *hours = [1, 24][*i];
                                        cx.notify()
                                    }
                                }),
                            )
                            .self_start(),
                        )
                        .child(t("ui-sec-ban-hint"))
                }
            }
            (Jail { rule }, Draft::Jail { attempts, settings }) => {
                title = format!("{} · {}", t("ui-sec-rule-edit"), rule.name);
                submit = t("ui-save");
                valid = ui::input_value(attempts, cx).parse::<u32>().is_ok_and(|n| n > 0);
                let picker = |seconds, window| {
                    let change = cx.listener(move |s, v: &u32, _, cx| {
                        if let Draft::Jail { settings, .. } = &mut s.draft {
                            if window {
                                settings.findtime = *v
                            } else {
                                settings.bantime = *v
                            }
                            cx.notify()
                        }
                    });
                    duration(seconds, window, false, theme, change)
                };
                body = body
                    .child(
                        div()
                            .flex()
                            .gap(px(metrics.spacing[1]))
                            .child(field(attempts, "ui-sec-attempts", None, theme).flex_1())
                            .child(picker(settings.findtime, true))
                            .child(picker(settings.bantime, false)),
                    )
                    .child(t("ui-sec-rule-note"));
                if let Some(issue) = m.issue() {
                    body = body.child(ui::panel_banner(issue.message.clone(), theme).alert())
                }
            }
            _ => return div().into_any_element(),
        }
        let mut actions = ui::actions_row(theme)
            .when_some(footer, |d, key| d.child(caption(key, theme).min_w_0()))
            .child(div().flex_1());
        if close {
            width = ui::FORM_SMALL;
            submit = t("ui-close")
        } else {
            actions = actions.child(
                ui::button(t(cancel), ButtonKind::Secondary, ControlSize::Regular)
                    .id("sec-cancel")
                    .on_click(cx.listener(|s, _, _, cx| s.reply(false, cx)))
                    .build(theme),
            )
        }
        actions = actions.child(
            ui::button(submit, ButtonKind::Primary, ControlSize::Regular)
                .id(if close { "sec-close" } else { "sec-submit" })
                .disabled(!close && (!valid || self.blocked(m)))
                .on_click(cx.listener(|s, _, _, cx| s.reply(true, cx)))
                .build(theme),
        );
        ui::form_dialog(title, None, body, actions, theme, cx.listener(|s, ok: &bool, _, cx| s.reply(*ok, cx)))
            .width(width * metrics.scale)
            .life(self.life)
            .on_exit(cx.listener(|s, _, _, cx| s.apply(false, cx)))
            .into_any_element()
    }
}
pub(super) struct LoginRows {
    warning: Option<SharedString>,
    empty: bool,
    totals: [SharedString; 2],
    days: Vec<Day>,
    attackers: Vec<Source>,
    recent: Vec<(SharedString, SharedString)>,
}
struct Day {
    label: SharedString,
    date: SharedString,
    ok: f32,
    failed: f32,
}
struct Source {
    address: SharedString,
    detail: SharedString,
    banned: bool,
    can_ban: bool,
}
impl LoginRows {
    pub(super) fn new(log: rokan_app::manage::Logins, bannable: Vec<String>) -> Self {
        let warning = logins_warning(&log).map(Into::into);
        let peak = log.days.iter().map(|d| u64::from(d.ok) + u64::from(d.failed)).max().unwrap_or_default().max(1) as f32;
        let totals = log.days.iter().fold([0u64; 2], |[a, b], d| [a + u64::from(d.ok), b + u64::from(d.failed)]);
        let empty = totals == [0, 0] && log.attackers.is_empty() && log.recent.is_empty();
        let labels = |[a, b]: [u64; 2]| [arg("ui-sec-ok", "n", count(a)), arg("ui-sec-fail", "n", count(b))];
        let days = log
            .days
            .into_iter()
            .map(|d| {
                let [ok, fail] = labels([d.ok.into(), d.failed.into()]);
                Day {
                    label: format!("{} · {ok} · {fail}", d.day).into(),
                    date: d.day.get(d.day.len().saturating_sub(5)..).unwrap_or(&d.day).to_owned().into(),
                    ok: if d.ok == 0 { 0. } else { (80. * d.ok as f32 / peak).max(2.) },
                    failed: 80. * d.failed as f32 / peak,
                }
            })
            .collect();
        let attackers = log
            .attackers
            .into_iter()
            .map(|a| Source {
                can_ban: bannable.contains(&a.address),
                address: a.address.into(),
                banned: a.banned,
                detail: tf(
                    "ui-sec-last",
                    &[("n", Arg::Str(count(a.failed.into()))), ("time", Arg::Str(manage_time(a.last, false)))],
                )
                .into(),
            })
            .collect();
        let recent = log
            .recent
            .into_iter()
            .map(|r| {
                let method = match r.method {
                    LoginMethod::Publickey => "ui-sec-key",
                    LoginMethod::Password => "ui-auth-password",
                    LoginMethod::KeyboardInteractive => "ui-sec-kbd-method",
                };
                (
                    format!("{} · {}", r.user, r.address).into(),
                    format!("{} · {}", t(method), manage_time(r.at, false)).into(),
                )
            })
            .collect();
        Self {
            warning,
            empty,
            totals: labels(totals).map(Into::into),
            days,
            attackers,
            recent,
        }
    }
}
fn login_dialog(m: &ManageStore, theme: &Theme) -> Div {
    let metrics = &theme.metrics;
    let mut body = ui::vstack(metrics.spacing[1]).line_height(px(16. * metrics.scale));
    if let Some(failure) = &m.security.failure {
        return body
            .child(ui::panel_banner(failure.message.clone(), theme).alert())
            .when_some(failure.detail.clone(), |d, msg| d.child(ui::diagnostic("login-failure", msg, theme)));
    }
    let Some(rows) = &m.security.logins else {
        return body.flex_row().items_center().child(ui::spinner(theme)).child(t("ui-sec-loading"));
    };
    if let Some(warning) = &rows.warning {
        body = body.child(
            ui::panel_banner(warning.clone(), theme)
                .into_element()
                .line_height(px(15. * metrics.scale))
                .debug_selector(|| "login-warning".into()),
        )
    }
    if rows.empty {
        return body.child(t("ui-sec-empty"));
    }
    let mut chart = div().flex().items_end().gap(px(metrics.spacing[1]));
    for (i, day) in rows.days.iter().enumerate() {
        let bars = div()
            .id(("sec-day", i))
            .role(gpui_kit::Role::Image)
            .aria_label(day.label.clone())
            .flex()
            .flex_col()
            .items_center()
            .flex_1()
            .child(div().w_full().h(px(day.ok * metrics.scale)).bg(theme.color(StatusOk)))
            .child(div().w_full().h(px(day.failed * metrics.scale)).bg(theme.color(TextAlert)).opacity(0.75))
            .child(
                div()
                    .text_size(px(metrics.caption))
                    .line_height(px(15. * metrics.scale))
                    .child(day.date.clone()),
            );
        chart = chart.child(div().flex_1().child(ui::tooltip(("day-tip", i), day.label.clone(), bars, theme)))
    }
    let section = |key: &str| {
        div()
            .mt(px(metrics.spacing[3]))
            .pt(px(metrics.spacing[3] + metrics.spacing[1]))
            .border_t(px(metrics.separator))
            .border_color(theme.color(Hairline))
            .font_weight(ui::SEMIBOLD)
            .child(t(key))
    };
    body = body
        .child(
            div()
                .flex()
                .gap(px(metrics.spacing[1]))
                .child(div().text_color(theme.color(StatusOk)).child(rows.totals[0].clone()))
                .child(div().text_color(theme.color(TextAlert)).child(rows.totals[1].clone())),
        )
        .child(chart)
        .child(section("ui-sec-attackers"));
    for (i, a) in rows.attackers.iter().enumerate() {
        let mut row = ui::panel_table_row(false, false, theme)
            .child(div().font_family(theme.terminal_family.clone()).child(a.address.clone()))
            .child(a.detail.clone())
            .child(div().flex_1());
        if a.banned {
            row = row.child(t("ui-sec-banned"))
        } else if a.can_ban {
            let model = m.model.clone();
            let address = a.address.clone();
            row = row.child(
                ui::button(t("ui-sec-ban"), ButtonKind::Text, ControlSize::Compact)
                    .id(("ban-attacker", i))
                    .on_click(move |_, _, _| model.set_security_sheet(Some(Ban { address: address.to_string() })))
                    .build(theme),
            )
        }
        body = body.child(row)
    }
    body = body.child(section("ui-sec-recent"));
    for (i, (text, meta)) in rows.recent.iter().enumerate() {
        body = body.child(
            div()
                .flex()
                .items_center()
                .h(px(metrics.h28))
                .debug_selector(move || format!("login-recent-{i}"))
                .gap(px(metrics.spacing[1]))
                .px(px(metrics.spacing[2]))
                .child(text.clone())
                .child(div().flex_1())
                .child(div().text_size(px(metrics.caption)).text_color(theme.color(TextTertiary)).child(meta.clone())),
        )
    }
    div().child(
        ui::scroll(
            "sec-results",
            div().debug_selector(|| "sec-results".into()).max_h(px(metrics.h32 * 16.)),
            ui::ScrollAxis::Vertical,
        )
        .child(body),
    )
}
