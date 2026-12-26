//! Mirrors StatusBanner, AuthBanner, KeepBanner and HostKeyPanel.swift.
//! A key Rokan saved shows its date from the keys model, which nothing else reloads after a trust, so opening the dialog
//! does. Never resolve a replacement issue using an earlier dialog's approval.
//! The keep banner starts the installation itself, so that a refused call shows in this pane's banner only.
use super::{login_failure::auto_show, page::*};
use rokan_app::{
    app::AppPage,
    i18n::{Arg, tf},
    keys::KnownHostRow,
};
use ui::{ButtonKind, ControlSize};

pub(super) enum Sheet {
    Sync(super::sync::Selection),
    Key(String, HostKeyIssue),
    Login(String, u64, LoginFailure, bool),
}
fn details(k: &HostKeyIssue) -> bool {
    matches!(k.kind, HostKeyKind::Mismatch | HostKeyKind::CertAuthority)
}
fn approval(k: &HostKeyIssue) -> Option<&'static str> {
    match (k.kind, k.action) {
        (HostKeyKind::Mismatch, Some(HostKeyAction::Replace)) => Some("ui-hostkey-replace"),
        (HostKeyKind::CertAuthority, Some(HostKeyAction::Trust)) => Some("ui-hostkey-trust"),
        _ => None,
    }
}
const OWN: &str = "Rokan";
pub(super) fn known_detail(k: &HostKeyIssue, known: &KnownKeyView, rows: &[KnownHostRow]) -> String {
    let own = |h: &&KnownHostRow| known.source == OWN && h.host == k.host && h.port == k.port && h.fingerprint == known.fingerprint;
    match rows.iter().find(own) {
        Some(h) => format!(
            "{} · {} · {}",
            h.algorithm,
            known.source,
            tf("ui-hostkey-saved", &[("date", Arg::Str(h.added.clone()))])
        ),
        None => known.source.clone(),
    }
}
impl TerminalPage {
    fn show_key(&mut self, id: String, k: HostKeyIssue, cx: &mut Context<Self>) {
        if k.known.iter().any(|known| known.source == OWN) {
            let keys = self.store.read(cx).core().keys();
            cx.spawn(async move |_, _| {
                let _ = keys.reload().await;
            })
            .detach()
        }
        self.sheet = Some(Sheet::Key(id, k));
        self.life = Default::default()
    }
    pub(crate) fn sync_sheets(&mut self, visible: bool, covered: bool, cx: &mut Context<Self>) {
        if !visible {
            self.reviewed.clear();
            self.logins.clear();
            self.sheet = None;
            self.life = Default::default();
            return;
        }
        let store = self.store.read(cx);
        let state = store.sessions();
        self.dismissed.retain(|id, status| session(state, id).is_some_and(|v| *status == v.status));
        self.installs.retain(|id, _| session(state, id).is_some_and(|v| v.keep_notice.is_some()));
        let focus = state.focused.as_deref().unwrap_or_default();
        let s = session(state, focus);
        self.logins
            .retain(|id, _| id == focus && s.is_some_and(|v| matches!(v.status, SessionStatus::Failed { .. })));
        self.reviewed.retain(|id, _| id == focus && s.is_some_and(|v| v.host_key.is_some()));
        if let Some(Sheet::Sync(sel)) = &mut self.sheet {
            sel.refresh(state)
        }
        let invalid = match &self.sheet {
            Some(Sheet::Login(id, g, ..)) => !s.is_some_and(|v| v.id == *id && v.generation == *g && matches!(v.status, SessionStatus::Failed { .. })),
            Some(Sheet::Key(id, k)) => !s.is_some_and(|v| v.id == *id && v.host_key.as_ref() == Some(k)),
            Some(Sheet::Sync(_)) => false,
            None => false,
        };
        if invalid {
            self.sheet = None;
            self.life = Default::default();
        }
        let Some(s) = s else { return };
        if self.sheet.is_some() || covered {
            return;
        }
        if let Some(k) = &s.host_key {
            if details(k) && self.reviewed.get(focus) != Some(&k.issue) && !self.resolving.contains(focus) {
                self.reviewed.insert(focus.to_owned(), k.issue);
                self.show_key(focus.to_owned(), k.clone(), cx)
            }
        } else if matches!(s.status, SessionStatus::Failed { .. })
            && auto_show(&s.id, s.generation, focus, self.logins.get(focus).copied())
            && let Some(f) = store.core().sessions().login_failure(s.id.clone(), s.generation)
        {
            self.login(s.id.clone(), s.generation, f, cx)
        }
    }
    pub(super) fn end(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let sessions = store.core().sessions();
        if let Some(generation) = session(store.sessions(), &id).map(|s| s.generation)
            && let Some(text) = sessions.begin_end(id.clone(), generation)
        {
            let asked = id.clone();
            crate::sheet::ask(
                move |_| ui::confirm_dialog(text.title.clone(), text.message.clone(), text.action.clone(), true),
                move |s| {
                    s.boot().page == AppPage::Terminal
                        && s.sessions().ending.as_ref() == Some(&asked)
                        && session(s.sessions(), &asked).is_some_and(|now| now.generation == generation)
                },
                move |yes, _, cx| cx.spawn(async move |_| sessions.finish_end(id, generation, yes).await).detach(),
                w,
                cx,
            )
        }
    }
    pub(super) fn reply(&mut self, yes: bool, _w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        let sessions = self.store.read(cx).core().sessions();
        if let Some(Sheet::Sync(sel)) = &mut self.sheet
            && yes
            && !sel.save(&sessions)
        {
            cx.notify();
            return;
        }
        match &self.sheet {
            Some(Sheet::Key(id, k)) if yes && approval(k).is_some() => {
                let (id, issue) = (id.clone(), k.issue);
                self.resolving.insert(id.clone());
                cx.spawn(async move |weak, cx| {
                    let result = sessions.resolve_host_key(id.clone(), issue).await;
                    let _ = weak.update(cx, |p, cx| {
                        p.resolving.remove(&id);
                        if let Err(e) = result {
                            p.error = Some(e.to_string())
                        }
                        cx.notify()
                    });
                })
                .detach()
            }
            _ => {}
        }
        self.life.close(cx);
    }
    pub(super) fn sheet_exit(cx: &Context<Self>) -> impl Fn(&(), &mut Window, &mut App) + 'static {
        cx.listener(|p, _, _, _| {
            p.sheet = None;
            p.life = Default::default()
        })
    }
    pub(super) fn dismiss(&self, label: &'static str, cx: &Context<Self>) -> AnyElement {
        ui::button(t(label), ButtonKind::Secondary, ControlSize::Regular)
            .disabled(self.life.closing())
            .on_click(cx.listener(|p, _, w, cx| p.reply(false, w, cx)))
            .build(self.store.read(cx).theme())
            .into_any_element()
    }
    pub(super) fn sheet_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        if !store.prompts().pending.is_empty() {
            return None;
        }
        let theme = store.theme();
        Some(match self.sheet.as_ref()? {
            Sheet::Sync(sel) => self.sync_sheet(sel, cx),
            Sheet::Login(_, _, failure, missing) => self.login_view(failure, *missing, cx),
            Sheet::Key(_, k) => {
                let m = &theme.metrics;
                let mut fields = ui::scroll(
                    "host-key-details",
                    div().flex().flex_col().gap(px(m.spacing[2])).max_h(px(m.editor_advanced_height)),
                    ui::ScrollAxis::Vertical,
                );
                let title = if k.kind == HostKeyKind::Mismatch {
                    fields = fields.child(tf("ui-hostkey-changed-note", &[("name", Arg::Str(k.hop.clone()))]));
                    t("ui-hostkey-changed-title")
                } else {
                    k.state.clone()
                };
                fields = fields.child(ui::key_value_line(
                    "address",
                    t("ui-login-address"),
                    format!("{}:{}", k.host, k.port),
                    true,
                    theme,
                ));
                let fingerprint = |label: &str, detail: &str, value: &str| {
                    div()
                        .flex()
                        .flex_col()
                        .child(format!("{} · {detail}", t(label)))
                        .child(div().font_family(theme.terminal_family.clone()).child(value.to_owned()))
                };
                for known in &k.known {
                    let detail = known_detail(k, known, &store.keys().known_hosts);
                    fields = fields.child(fingerprint("ui-hostkey-known", &detail, &known.fingerprint))
                }
                fields = fields.child(fingerprint("ui-hostkey-presented", &k.algorithm, &k.fingerprint));
                let buttons = div()
                    .flex()
                    .gap(px(m.spacing[2]))
                    .child(self.dismiss("ui-cancel", cx))
                    .when_some(approval(k), |e, key| {
                        e.child(
                            ui::button(t(key), ButtonKind::Primary, ControlSize::Regular)
                                .disabled(self.life.closing())
                                .on_click(cx.listener(|p, _, w, cx| p.reply(true, w, cx)))
                                .build(theme),
                        )
                    });
                ui::form_dialog(title, None, fields, buttons, theme, cx.listener(|p, _, w, cx| p.reply(false, w, cx)))
                    .life(self.life)
                    .on_exit(Self::sheet_exit(cx))
                    .into_any_element()
            }
        })
    }
    fn install(&mut self, id: String, cx: &mut Context<Self>) {
        self.installs.remove(&id);
        cx.notify();
        let sessions = self.store.read(cx).core().sessions();
        cx.spawn(async move |weak, cx| {
            if let Err(e) = sessions.install_agent(id.clone()).await {
                let _ = weak.update(cx, |p, cx| {
                    p.installs.insert(id, e.to_string());
                    cx.notify()
                });
            }
        })
        .detach()
    }
    pub(super) fn banners(&self, s: &SessionView, cx: &Context<Self>) -> Vec<Div> {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let mut bars = Vec::new();
        let frame = |content: Div| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .px(px(m.spacing[2]))
                .gap(px(m.spacing[1]))
                .min_h(px(m.h32))
                .bg(theme.color(Toolbar))
                .text_size(px(m.caption))
                .child(content.min_w_0().flex_1())
        };
        let bar = |msg: String| frame(div().truncate().child(msg));
        let action = |key: &'static str| ui::button(t(key), ButtonKind::Text, ControlSize::Compact).id(gpui_kit::SharedString::from(format!("{key}-{}", s.id)));
        let sessions = store.core().sessions();
        let retry = |key| {
            let id = s.id.clone();
            let sessions = sessions.clone();
            action(key)
                .on_click(cx.listener(move |p, _, _, cx| {
                    if let Err(e) = sessions.reconnect(id.clone()) {
                        p.error = Some(e.to_string());
                        cx.notify()
                    }
                }))
                .build(theme)
        };
        if let Some(k) = &s.host_key {
            let mut row = bar(k.state.clone());
            if k.kind == HostKeyKind::Unknown {
                row = row.child(retry("ui-reconnect"))
            } else if details(k) {
                let id = s.id.clone();
                let k = k.clone();
                row = row.child(
                    action("ui-host-key-review")
                        .disabled(self.resolving.contains(&id))
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.store.read(cx).core().review_host_key(id.clone());
                            p.show_key(id.clone(), k.clone(), cx);
                            cx.notify()
                        }))
                        .build(theme),
                )
            }
            bars.push(row)
        } else if !self.dismissed.contains_key(&s.id)
            && let Some(content) = connection_banner(s.clone())
        {
            let mut row = bar(match &content.detail {
                Some(detail) => format!("{} · {detail}", content.text),
                None => content.text,
            });
            if content.route
                && let SessionTarget::Ssh { connection, .. } = &s.target
            {
                let entry = rokan_app::route::RouteEntry::Terminal {
                    connection: connection.clone(),
                };
                row = row.child(
                    action("ui-route-title")
                        .icon(Glyph::Path)
                        .on_click(move |_, w, cx| w.dispatch_action(Box::new(crate::shortcuts::OpenRoute { entry: entry.clone() }), cx))
                        .build(theme),
                );
            }
            if content.edit
                && let SessionTarget::Ssh { connection, .. } = &s.target
            {
                let id = sessions
                    .login_failure(s.id.clone(), s.generation)
                    .map_or_else(|| connection.clone(), |f| f.connection);
                row = row.child(
                    action("ui-host-login-edit")
                        .on_click(move |_, w, cx| {
                            w.dispatch_action(
                                Box::new(OpenEditor {
                                    id: Some(id.clone()),
                                    ..Default::default()
                                }),
                                cx,
                            )
                        })
                        .build(theme),
                );
            }
            if matches!(s.status, SessionStatus::Failed { .. })
                && let Some(f) = sessions.login_failure(s.id.clone(), s.generation)
            {
                let id = s.id.clone();
                let g = s.generation;
                row = row.child(
                    action("ui-hostkey-details")
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.store.read(cx).core().sessions().focus(id.clone());
                            p.login(id.clone(), g, f.clone(), cx)
                        }))
                        .build(theme),
                )
            }
            if content.reconnect {
                row = row.child(retry(if content.retrying { "ui-session-retry-now" } else { "ui-session-retry" }))
            }
            let id = s.id.clone();
            let core = sessions.clone();
            if content.retrying {
                row = row.child(action("ui-host-stop").on_click(move |_, _, _| core.stop_reconnecting(id.clone())).build(theme))
            } else if content.cancel {
                row = row.child(action("ui-cancel").on_click(move |_, _, _| core.cancel_connection(id.clone())).build(theme))
            } else if content.close {
                let status = s.status.clone();
                row = row.child(
                    action("ui-close")
                        .on_click(cx.listener(move |p, _, _, cx| {
                            p.dismissed.insert(id.clone(), status.clone());
                            cx.notify()
                        }))
                        .build(theme),
                )
            }
            bars.push(row)
        }
        if !matches!(s.status, SessionStatus::Failed { .. })
            && let SessionTarget::Ssh { connection, .. } = &s.target
        {
            bars.extend(store.prompts().banners.iter().filter(|b| &b.connection == connection).map(|b| {
                let (connection, hop) = (b.connection.clone(), b.hop.clone());
                let prompts = store.core().prompts();
                let key = format!("{}-{hop}", s.id);
                let text = ui::scroll(gpui_kit::SharedString::from(format!("auth-banner-{key}")), div(), ui::ScrollAxis::Vertical)
                    .max_h(px(m.h20 * 6.))
                    .child(b.text.clone());
                let name = b.jump.clone().map(|name| div().truncate().text_color(theme.color(TextSecondary)).child(name));
                frame(div().flex().flex_col().children(name).child(text))
                    .items_start()
                    .py(px(m.spacing[0]))
                    .child(
                        action("ui-banner-dismiss")
                            .id(gpui_kit::SharedString::from(format!("auth-dismiss-{key}")))
                            .on_click(move |_, _, _| prompts.dismiss_banner(connection.clone(), hop.clone()))
                            .build(theme),
                    )
            }))
        }
        if let Some(n) = &s.keep_notice {
            let id = s.id.clone();
            let core = sessions.clone();
            let content = keep_banner(n.clone(), sessions.keep_agent(s.id.clone()));
            let text = div()
                .flex()
                .flex_col()
                .py(px(m.spacing[0]))
                .child(div().debug_selector(|| format!("keep-text-{}", s.id)).child(content.text))
                .when(content.busy || content.install, |e| {
                    e.child(
                        div()
                            .debug_selector(|| format!("keep-root-{}", s.id))
                            .text_color(theme.color(TextTertiary))
                            .child(t("monitor-agent-root-note")),
                    )
                })
                .children(content.note.map(|note| div().text_color(theme.color(TextTertiary)).child(note)))
                .children(self.installs.get(&s.id).filter(|_| content.busy || content.install).map(|error| {
                    ui::error_text_small(gpui_kit::SharedString::from(format!("keep-error-{}", s.id)), error.clone(), theme)
                        .debug_selector(|| format!("keep-error-{}", s.id))
                }));
            bars.push(
                frame(text)
                    .when(content.busy, |row| row.child(ui::spinner(theme)))
                    .when(content.install, |row| {
                        let id = s.id.clone();
                        row.child(
                            action("ui-agent-install")
                                .on_click(cx.listener(move |p, _, _, cx| p.install(id.clone(), cx)))
                                .build(theme),
                        )
                    })
                    .child(
                        action("ui-banner-dismiss")
                            .id("keep-dismiss")
                            .on_click(move |_, _, _| core.dismiss_keep_notice(id.clone()))
                            .build(theme),
                    ),
            )
        }
        if s.agent_forwarding_refused {
            let id = s.id.clone();
            bars.push(
                bar(t("ui-session-agent-forwarding-refused")).child(
                    action("ui-banner-dismiss")
                        .id("agent-dismiss")
                        .on_click(move |_, _, _| sessions.dismiss_agent_refusal(id.clone()))
                        .build(theme),
                ),
            )
        }
        bars
    }
}
