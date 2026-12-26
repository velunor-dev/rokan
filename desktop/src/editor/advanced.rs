//! Mirrors RokanViews/Editor/EditorAdvanced.swift and EditorModel.swift.
//! Capture the save count before confirmation. Use the shared revoke flow so manual
//! revocation always requires the additional confirmation from the backend.
use super::*;
use rokan_app::forwards::ForwardRow;

pub(super) fn action_label(action: DeploymentAction) -> &'static str {
    match action {
        DeploymentAction::Verify => "ui-deploy-verify",
        DeploymentAction::Resume => "ui-deploy-resume",
        DeploymentAction::Redeploy => "ui-deploy-redeploy",
    }
}
pub(crate) fn outcome_color(outcome: DeploymentOutcome) -> crate::theme::ThemeColorName {
    match outcome {
        DeploymentOutcome::Pending => TextSecondary,
        DeploymentOutcome::Done => StatusOk,
        DeploymentOutcome::Warning => StatusWarn,
        DeploymentOutcome::Failed => StatusAlert,
    }
}
impl Sheet {
    pub(super) fn ask_remove(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.busy() && !self.removing {
            self.question = Some(Question::Remove(key, self.saves));
            cx.notify()
        }
    }
    pub(super) fn remove_key(&mut self, key: String, cx: &mut Context<Self>) {
        self.removing = true;
        self.error = None;
        let editor = self.editor.clone();
        cx.spawn(async move |weak, cx| {
            let result = editor.remove_host_key(key).await;
            let _ = weak.update(cx, |s, cx| {
                s.removing = false;
                s.error = result.err().map(|e| e.to_string());
                cx.notify()
            });
        })
        .detach()
    }
    fn deploy(&mut self, id: String, action: DeploymentAction, cx: &mut Context<Self>) {
        if self.busy() || self.deploying {
            return;
        }
        self.deploying = true;
        self.error = None;
        cx.notify();
        let editor = self.editor.clone();
        cx.spawn(async move |weak, cx| {
            let result = editor.deployment_action(id, action).await;
            let _ = weak.update(cx, |s, cx| {
                s.deploying = false;
                s.error = result.err().map(|e| e.to_string());
                cx.notify()
            });
        })
        .detach()
    }
    fn revoke(&mut self, step: RevokeStep, cx: &mut Context<Self>) {
        self.deploying = false;
        self.error = None;
        match step {
            RevokeStep::Ask { prompt } => self.question = Some(Question::Revoke(Box::new(prompt))),
            RevokeStep::Failed { message } => self.error = Some(message),
            _ => {}
        }
        cx.notify()
    }
    pub(super) fn answer_revoke(&mut self, ticket: u64, yes: bool, cx: &mut Context<Self>) {
        self.deploying = true;
        let core = self.core.clone();
        cx.spawn(async move |weak, cx| {
            let step = core.answer_revoke(ticket, if yes { PromptAnswer::Action } else { PromptAnswer::Cancel }).await;
            let _ = weak.update(cx, |s, cx| s.revoke(step, cx));
        })
        .detach()
    }
    fn proxy(&mut self, kind: Option<ProxyKindInput>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if kind.is_none() {
            self.set(ProxyPassword, "", w, cx)
        }
        self.flush(w, cx);
        self.editor.set_proxy(kind.map(|kind| ProxyInput {
            kind,
            host: self.value(ProxyHost, cx),
            port: self.value(ProxyPort, cx),
            user: self.value(ProxyUser, cx),
        }));
        if kind.is_none() {
            for k in [ProxyHost, ProxyPort, ProxyUser] {
                self.set(k, "", w, cx)
            }
        }
        self.changed(cx)
    }
}
impl simple::Form<'_, '_> {
    pub(super) fn nav(&self, count: usize) -> impl IntoElement + use<> {
        let theme = self.theme;
        let m = &theme.metrics;
        let rows = self
            .column()
            .gap(px(m.spacing[0]))
            .w(px(m.editor_nav_width))
            .children(self.row.pages.iter().map(|page| {
                let item = page.section;
                let n = if item == Section::Forwards { count } else { page.count as usize };
                let selected = self.sheet.section == item;
                let label = page.title.clone();
                let id = gpui_kit::SharedString::from(format!("editor-section-{item:?}").to_lowercase());
                let row = ui::control(id, if n == 0 { label.clone() } else { format!("{label} {n}") }, theme)
                    .selected(selected)
                    .h(px(m.h32))
                    .w_full()
                    .px(px(m.spacing[2]))
                    .rounded(px(m.radius));
                let row = ui::list_nav::rove(ui::selectable(row, selected, ui::RowKind::Nav, theme), selected, &self.sheet.nav)
                    .child(div().flex_1().truncate().when(selected, |e| e.font_weight(ui::MEDIUM)).child(label))
                    .when(n > 0, |b| b.child(div().text_color(theme.color(TextSecondary)).child(n.to_string())))
                    .on_click(self.cx.listener(move |s, _, _, cx| {
                        s.section = item;
                        cx.notify()
                    }));
                if item == Section::Deployments {
                    ui::tooltip("editor-deployments-tip", t("ui-tip-deployments"), row, theme).into_any_element()
                } else {
                    row.into_any_element()
                }
            }));
        ui::list_nav::roving(
            ui::scroll(
                "editor-nav-scroll",
                div()
                    .w(px(m.editor_nav_width + 2. * m.spacing[2]))
                    .flex_none()
                    .p(px(m.spacing[2]))
                    .bg(theme.color(Panel)),
                ui::ScrollAxis::Vertical,
            ),
            &self.sheet.nav,
            true,
            ui::RowKind::Nav,
            t("ui-editor-mode-advanced"),
        )
        .on_key_down(self.cx.listener(|s, e: &gpui_kit::KeyDownEvent, w, cx| {
            if let Some(next) = ui::arrows(Some(s.section as usize), s.shown.pages.len()).focus(s.nav.row()).key(e, w, cx) {
                s.section = s.shown.pages[next].section;
                cx.notify()
            }
        }))
        .child(rows)
    }
    fn toggle(&self, key: &'static str, on: bool, apply: fn(&Editor, bool)) -> Div {
        let owner = self.cx.entity().downgrade();
        self.line()
            .items_center()
            .child(div().flex_1().child(t(key)))
            .child(ui::toggle(t(key), on, ButtonState::Normal, self.theme).on_change(move |on, _, w, cx| {
                let _ = owner.update(cx, |s, cx| {
                    if !s.busy() {
                        s.flush(w, cx);
                        apply(&s.editor, on);
                        s.changed(cx)
                    }
                });
            }))
    }
    pub(super) fn section(&self, rows: Vec<ForwardRow>) -> Div {
        let s = self.row;
        let theme = self.theme;
        let m = &theme.metrics;
        let body = self.column().gap(px(m.spacing[2]));
        match self.sheet.section {
            Section::Basic => body.child(self.address()).child(self.identity()).child(self.chips()),
            Section::Auth => body
                .when(!s.auth.is_empty(), |d| {
                    d.child(ui::tooltip("editor-auth-tip", t("ui-tip-auth-order"), self.ordered(true), theme))
                })
                .child(div().flex().child(self.add(true)))
                .children(self.error(Field::Auth))
                .when(s.auth.contains(&AuthChoice::Password), |d| d.child(self.password(Password)))
                .children(self.warning(false))
                .child(ui::tooltip(
                    "editor-forward-agent-tip",
                    t("ui-tip-forward-agent"),
                    self.toggle("ui-editor-forward-agent", s.forward_agent, Editor::set_forward_agent),
                    theme,
                ))
                .child(self.note("ui-editor-forward-agent-note")),
            Section::Network => {
                let selected = s.proxy.as_ref().map_or(0, |p| p.kind as usize + 1);
                let bar = ui::seg_control(
                    "editor-proxy",
                    [t("ui-proxy-none"), "SOCKS5".into(), "HTTP".into()].map(ui::Choice::new).into(),
                    selected,
                    Regular,
                    theme,
                    self.cx
                        .listener(|s, n: &usize, w, cx| s.proxy([None, Some(ProxyKindInput::Socks5), Some(ProxyKindInput::Http)][*n], w, cx)),
                );
                body.child(
                    self.line()
                        .items_center()
                        .child(div().flex().flex_1().font_weight(ui::SEMIBOLD).child(ui::tooltip(
                            "editor-jump-tip",
                            t("ui-tip-jump"),
                            t("ui-editor-jump"),
                            theme,
                        )))
                        .child(self.add(false)),
                )
                .when(!s.jump.is_empty(), |d| d.child(self.ordered(false)))
                .children(self.error(Field::Jump))
                .child(div().mt(px(m.spacing[1])).font_weight(ui::SEMIBOLD).child(t("ui-editor-proxy")))
                .child(div().flex().child(ui::tooltip("editor-proxy-tip", t("ui-tip-proxy"), bar, theme)))
                .children(self.error(Field::Proxy))
                .when(s.proxy.is_some(), |d| {
                    d.child(
                        self.line()
                            .child(self.field(ProxyHost).flex_1())
                            .child(self.field(ProxyPort).w(px(m.editor_advanced_width * 18. / 215.))),
                    )
                    .child(self.line().child(self.field(ProxyUser).flex_1()).child(self.password(ProxyPassword).flex_1()))
                })
                .children(self.warning(true))
            }
            Section::Session => body
                .child(ui::tooltip(
                    "editor-keep",
                    t("ui-editor-keep-help"),
                    self.toggle("ui-editor-keep", s.keep, Editor::set_keep),
                    theme,
                ))
                .child(self.toggle("ui-editor-shell-integration", s.shell_integration, Editor::set_shell_integration))
                .child(self.note("ui-editor-shell-integration-note"))
                .child(ui::tooltip("editor-startup-tip", t("ui-tip-startup"), self.field(Startup), theme))
                .child(
                    self.line()
                        .child(ui::tooltip(
                            "editor-keepalive-tip",
                            t("ui-tip-keepalive"),
                            self.select("ui-editor-keepalive", &s.options.keepalives, &s.keepalive, Editor::set_keepalive)
                                .children(self.error(Field::Keepalive)),
                            theme,
                        ))
                        .child(ui::tooltip(
                            "editor-encoding-tip",
                            t("ui-tip-encoding"),
                            self.select("ui-editor-encoding", &s.options.encodings, &s.encoding, Editor::set_encoding)
                                .children(self.error(Field::Encoding)),
                            theme,
                        )),
                ),
            Section::Forwards => self.forwards(rows),
            Section::HostKeys => {
                body.when(s.host_keys.is_empty(), |d| d.child(self.note("ui-editor-hostkeys-none")))
                    .children(s.host_keys.iter().enumerate().map(|(i, key)| {
                        let value = key.fingerprint.clone();
                        self.line()
                            .items_center()
                            .child(key.algorithm.clone())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(theme.terminal_family.clone())
                                    .child(base::SelectableText::new(("editor-hostkey", i), value.clone())),
                            )
                            .child(
                                ui::button(t("ui-remove"), Secondary, Compact)
                                    .id(("editor-hostkey-remove", i))
                                    .disabled(self.sheet.removing || self.sheet.busy())
                                    .on_click(self.cx.listener(move |s, _, _, cx| s.ask_remove(value.clone(), cx)))
                                    .build(theme),
                            )
                    }))
            }
            Section::Deployments => body
                .when(s.deployments.is_empty(), |d| d.child(self.note("ui-editor-deployments-none")))
                .children(s.deployments.iter().enumerate().map(|(n, row)| {
                    let status = &row.status;
                    let disabled = self.sheet.busy() || self.sheet.deploying;
                    let color = outcome_color(status.outcome);
                    let line = self
                        .line()
                        .items_center()
                        .child(div().flex_1().child(row.key_name.clone()))
                        .when_some(status.action, |d, a| {
                            let id = row.id.clone();
                            d.child(
                                ui::button(t(action_label(a)), Secondary, Compact)
                                    .id(("editor-deploy", n))
                                    .disabled(disabled)
                                    .on_click(self.cx.listener(move |s, _, _, cx| s.deploy(id.clone(), a, cx)))
                                    .build(theme),
                            )
                        })
                        .when_some(status.revoke_action.zip(s.id.clone()), |d, (a, connection)| {
                            let id = row.id.clone();
                            let label = format!("{} · {}", s.name, row.key_name);
                            d.child(
                                ui::button(
                                    t(match a {
                                        RevokeAction::Revoke => "ui-deploy-revoke",
                                        RevokeAction::Resume => "ui-deploy-revoke-resume",
                                    }),
                                    Secondary,
                                    Compact,
                                )
                                .id(("editor-revoke", n))
                                .disabled(disabled)
                                .on_click(self.cx.listener(move |s, _, _, cx| {
                                    if !s.busy() && !s.deploying {
                                        s.revoke(s.core.begin_revoke(connection.clone(), id.clone(), label.clone()), cx)
                                    }
                                }))
                                .build(theme),
                            )
                        });
                    self.column()
                        .gap(px(m.spacing[1]))
                        .child(line)
                        .child(div().text_color(theme.color(color)).child(format!("{} · {}", status.write, status.verify)))
                        .children(status.detail.clone())
                        .children(status.revoke.clone())
                        .children(status.revoke_notes.clone())
                })),
            Section::Notes => body.child(self.field(Notes)),
        }
    }
}
