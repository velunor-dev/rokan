//! Mirrors RokanViews/Ai/AiSheets.swift. The model ticket owns the entire
//! editor-to-created transition. Neither the catalog nor the store owns the result.
//! A key is saved from the one draft `draft` builds on submit. Its expiry is None
//! only when "never" is chosen; an expiry that can't be computed refuses the save.
//! A window can be too short for a sheet, so the fields scroll and never push the buttons out of the window.
use super::*;
use base::input::{InputEvent, InputState};
use jiff::tz::TimeZone;
use std::collections::BTreeSet;
pub(super) struct Sheet {
    pub store: Entity<Store>,
    pub model: Arc<AiModel>,
    pub ticket: u64,
    pub name: Entity<InputState>,
    pub secret: Option<secret_form::Draft>,
    pub custom: Entity<InputState>,
    groups: bool,
    pub ids: BTreeSet<String>,
    grants: BTreeSet<String>,
    tier: Tier,
    desktop: DesktopTier,
    pub expiry: usize,
    key: Option<KeyRow>,
    pub created: Option<CreatedKey>,
    pub arguments: Option<String>,
    life: ui::SheetLife,
}
pub fn edit(store: Entity<Store>, key: Option<KeyRow>, w: &mut Window, cx: &mut App) {
    let model = store.read(cx).core().ai();
    model.edit_key(key);
    present(store, model.state().presentation, None, w, cx);
}
pub fn open(store: Entity<Store>, request: Arc<AiRequest>, w: &mut Window, cx: &mut App) {
    w.spawn(cx, async move |cx| {
        if let Ok(result) = request.wait().await {
            let _ = cx.update(|w, cx| match result {
                AiResult::Arguments { ticket, text } => present(store, ticket, Some(text), w, cx),
                draft => secret_form::present(store, draft, w, cx),
            });
        }
    })
    .detach()
}
pub fn input(key: &str, value: String, masked: bool, w: &mut Window, cx: &mut Context<Sheet>) -> Entity<InputState> {
    let placeholder = if matches!(key, "ui-ai-secret-var-name" | "ui-ai-secret-value") {
        t(key)
    } else {
        String::new()
    };
    let input = ui::input_state(t(key), placeholder, masked, w, cx);
    ui::fill_input(&input, value, w, cx);
    cx.subscribe(&input, |_, _, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            cx.notify()
        }
    })
    .detach();
    input
}
pub fn present(store: Entity<Store>, ticket: u64, arguments: Option<String>, w: &mut Window, cx: &mut App) -> Option<Entity<Sheet>> {
    let model = store.read(cx).core().ai();
    if !model.presented(ticket) {
        return None;
    }
    let key = model.state().editing;
    let view = cx.new(|cx: &mut Context<Sheet>| {
        let (expires, zone) = (key.as_ref().and_then(|r| r.expires_at), rokan_app::zone::local());
        let (groups, ids) = match key.as_ref().map(|k| &k.scope) {
            Some(Scope::Groups { ids }) => (true, ids.iter().cloned().collect()),
            Some(Scope::Connections { ids }) => (false, ids.iter().cloned().collect()),
            None => (false, BTreeSet::new()),
        };
        cx.observe_in(&store.read(cx).features.ai.clone(), w, |s, _, w, cx| {
            if !s.model.presented(s.ticket) {
                s.close(w, cx)
            }
            cx.notify()
        })
        .detach();
        cx.observe_in(&store, w, |s, _, w, cx| {
            if !s.model.presented(s.ticket) {
                s.close(w, cx)
            }
        })
        .detach();
        cx.on_release_in(w, |s, w, cx| {
            s.clear(w, cx);
            if s.model.presented(s.ticket) {
                s.model.dismiss()
            }
        })
        .detach();
        Sheet {
            secret: None,
            name: input("ui-key-name", key.as_ref().map_or_else(String::new, |k| k.name.clone()), false, w, cx),
            custom: input(
                "ui-ai-expires",
                zone.as_ref()
                    .and_then(|zone| {
                        let at = expires.filter(|&ts| ts > now()).or_else(|| format::days_later(now(), 1, zone))?;
                        Some(format::date_time(at, zone))
                    })
                    .unwrap_or_default(),
                false,
                w,
                cx,
            ),
            tier: key.as_ref().map_or(Tier::ReadOnly, |r| r.tier),
            desktop: key.as_ref().map_or(DesktopTier::None, |r| r.desktop),
            expiry: if expires.is_some() { 5 } else { 3 },
            ids,
            groups,
            grants: key.as_ref().map(|k| k.secret_ids.iter().cloned().collect()).unwrap_or_default(),
            key,
            created: None,
            arguments,
            model,
            store,
            ticket,
            life: Default::default(),
        }
    });
    crate::sheet::present(view.clone().into(), w, cx);
    Some(view)
}
impl Sheet {
    fn clear(&mut self, w: &mut Window, cx: &mut App) {
        if let Some(d) = self.secret.take() {
            d.clear(w, cx)
        }
        self.created = None;
        self.arguments = None
    }
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.life.close(cx) {
            return;
        }
        self.clear(w, cx);
        if self.model.presented(self.ticket) {
            self.model.dismiss()
        }
    }
    fn expires(&self, now: i64, zone: Option<&TimeZone>, cx: &App) -> Option<Option<i64>> {
        Some(match self.expiry {
            3 => None,
            4 => Some(format::parse_expiry(&ui::input_value(&self.custom, cx), now, zone?)?),
            5 => Some(self.key.as_ref()?.expires_at?),
            n => Some(format::days_later(now, *[7, 30, 90].get(n)?, zone?)?),
        })
    }
    pub(super) fn draft(&self, now: i64, zone: Option<&TimeZone>, cx: &App) -> Option<KeyDraftInput> {
        let name: String = ui::input_value(&self.name, cx).trim().into();
        if name.is_empty() || self.key.is_none() && self.ids.is_empty() && self.grants.is_empty() {
            return None;
        }
        Some(KeyDraftInput {
            name,
            tier: self.tier,
            desktop: self.desktop,
            scope: self.scope(),
            expires_at: self.expires(now, zone, cx)?,
            secret_ids: self.grants.iter().cloned().collect(),
        })
    }
    fn valid(&self, cx: &App) -> bool {
        if let Some(d) = &self.secret {
            return self.model.state().sheet == Some(AiSheet::SecretPreview) || d.check(&self.name, cx).valid;
        }
        self.draft(now(), rokan_app::zone::local().as_ref(), cx).is_some()
    }
    pub fn reply(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.life.closing() || self.model.state().saving || !self.model.presented(self.ticket) {
            return;
        }
        if !yes || self.created.is_some() || self.arguments.is_some() {
            self.close(w, cx);
            return;
        }
        if let Some(d) = &mut self.secret {
            if self.model.state().sheet == Some(AiSheet::SecretPreview) {
                self.model.accept_import();
            } else if d.check(&self.name, cx).valid {
                let input = d.take(ui::input_value(&self.name, cx).to_string(), w, cx);
                run(self.model.save_secret(self.ticket, d.id.clone(), input), cx);
                return;
            }
            cx.notify();
            return;
        }
        let Some(draft) = self.draft(now(), rokan_app::zone::local().as_ref(), cx) else {
            cx.notify();
            return;
        };
        if let Some(request) = self.model.save_key(self.ticket, self.key.as_ref().map(|k| k.id.clone()), draft) {
            cx.spawn(async move |weak, cx| {
                if let Ok(AiResult::Created { ticket, key }) = request.wait().await {
                    let _ = weak.update(cx, |s, cx| {
                        if s.model.presented(ticket) {
                            s.created = Some(key);
                            cx.notify()
                        }
                    });
                }
            })
            .detach()
        }
    }
    pub(super) fn permit(&mut self, tier: Tier, cx: &mut Context<Self>) {
        (self.tier, self.desktop) = (tier, desktop_tier_for(tier, self.desktop));
        cx.notify()
    }
    fn scope(&self) -> Scope {
        let ids = self.ids.iter().cloned().collect();
        if self.groups { Scope::Groups { ids } } else { Scope::Connections { ids } }
    }
    fn form(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let names = keys::Names::new(s);
        let m = &theme.metrics;
        let mut choices = vec![];
        for n in [7, 30, 90] {
            choices.push(ui::Choice::new(arg("ui-cert-days", "days", n.to_string())))
        }
        choices.extend([ui::Choice::new(t("ui-ai-never")), ui::Choice::new(t("ui-manage-custom"))]);
        if let Some(ts) = self.key.as_ref().and_then(|k| k.expires_at) {
            choices.push(ui::Choice::new(arg("ui-ai-until", "date", date(ts))))
        }
        let check = |id: &String, label: String, grant: bool| {
            let selected = if grant { &self.grants } else { &self.ids };
            let weak = cx.weak_entity();
            let id = id.clone();
            div()
                .id(gpui_kit::SharedString::from(id.clone()))
                .child(
                    ui::labeled_checkbox(label, selected.contains(&id), false, Normal, theme).on_change(move |_, _, _, cx| {
                        let _ = weak.update(cx, |s, cx| {
                            let set = if grant { &mut s.grants } else { &mut s.ids };
                            if !set.remove(&id) {
                                set.insert(id.clone());
                            }
                            cx.notify()
                        });
                    }),
                )
        };
        let list = || div().max_h(px(m.dock_min)).p(px(m.spacing[1])).rounded(px(m.radius)).bg(theme.color(Field));
        let targets = if self.groups {
            ui::scroll(
                "ai-groups",
                list().children(
                    names
                        .groups
                        .iter()
                        .zip(&s.hosts().groups)
                        .map(|((id, path, _), g)| check(id, format!("{} · {}", path, arg("ui-panel-hosts-count", "n", g.count.to_string())), false)),
                ),
                ui::ScrollAxis::Vertical,
            )
        } else {
            ui::scroll(
                "ai-hosts",
                list().children(names.targets.iter().map(|h| check(&h.id, format!("{} · {}", h.name, h.address), false))),
                ui::ScrollAxis::Vertical,
            )
        };
        let secrets = &s.features.ai.read(cx).catalog.secrets;
        let stack = || div().flex().flex_col().gap(px(m.spacing[0])).min_w_0();
        let caption = |text: String| div().text_size(px(m.caption)).text_color(theme.color(TextSecondary)).child(text);
        let note = |id| caption(t(id)).text_color(theme.color(TextTertiary));
        let selected = |key, count: usize| caption(format!("{} · {}", t(key), arg("ui-ai-selected", "n", count.to_string())));
        let expires = stack()
            .w(px(m.sidebar_width))
            .child(caption(t("ui-ai-expires")))
            .child(ui::dropdown(
                t("ui-ai-expires"),
                choices,
                self.expiry,
                theme,
                cx.listener(|s, i, _, cx| {
                    s.expiry = *i;
                    cx.notify()
                }),
            ))
            .when(self.expiry == 4, |e| {
                e.child(ui::text_input(&self.custom, theme).mono(true).build())
                    .when(self.expires(now(), rokan_app::zone::local().as_ref(), cx).is_none(), |e| {
                        e.child(ui::error_text("ai-future", t("ui-ai-future"), theme))
                    })
            });
        let tier = stack()
            .child(caption(t("ui-ai-tier")))
            .child(
                ui::seg_control(
                    "ai-tier",
                    [Tier::ReadOnly, Tier::Full].map(|v| ui::Choice::new(tier_label(v))).into(),
                    (self.tier == Tier::Full) as usize,
                    Regular,
                    theme,
                    cx.listener(|s, i, _, cx| s.permit([Tier::ReadOnly, Tier::Full][*i], cx)),
                )
                .self_start(),
            )
            .child(if self.tier == Tier::Full {
                ui::warning_text("ai-tier-warning", keys::warning(&names.members(&self.scope())), theme)
                    .text_size(px(theme.metrics.caption))
                    .into_any_element()
            } else {
                note("ui-ai-read").into_any_element()
            });
        let levels = [DesktopTier::None, DesktopTier::View, DesktopTier::Control];
        let choices = levels.map(|level| {
            let mut choice = ui::Choice::new(desktop_label(level));
            if desktop_tier_for(self.tier, level) != level {
                let needs = t("ai-desktop-needs-run");
                choice.spoken = Some(format!("{} · {needs}", choice.title));
                choice.help = Some(needs);
                choice.enabled = false
            }
            choice
        });
        let desktop = stack()
            .child(caption(t("ai-desktop")))
            .child(
                ui::seg_control(
                    "ai-desktop",
                    choices.into(),
                    levels.iter().position(|level| *level == self.desktop).unwrap_or_default(),
                    Regular,
                    theme,
                    cx.listener(move |s, i: &usize, _, cx| {
                        s.desktop = levels[*i];
                        cx.notify()
                    }),
                )
                .self_start(),
            )
            .child(caption(desktop_note(self.desktop)).text_color(theme.color(TextTertiary)))
            .when(self.desktop != DesktopTier::None, |e| {
                e.child(ui::warning_text("ai-desktop-warning", t("ai-desktop-warning"), theme).text_size(px(m.caption)))
                    .child(note("ai-desktop-hosts-note").debug_selector(|| "ai-desktop-hosts".into()).mt(px(m.spacing[0])))
            });
        let scope = stack()
            .flex_1()
            .child(div().flex().child(ui::tooltip(
                "ai-scope-tip",
                t("ui-tip-ai-scope"),
                selected("ui-ai-scope", self.ids.len()),
                theme,
            )))
            .child(
                ui::seg_control(
                    "ai-scope",
                    ["ui-ai-groups", "ui-ai-hosts"].map(|k| ui::Choice::new(t(k))).into(),
                    usize::from(!self.groups),
                    Compact,
                    theme,
                    cx.listener(|s, i, _, cx| {
                        if s.groups != (*i == 0) {
                            s.groups = *i == 0;
                            s.ids.clear();
                            cx.notify()
                        }
                    }),
                )
                .self_start(),
            )
            .child(targets)
            .when(self.groups, |e| e.child(note("ui-ai-groups-note")));
        let grants = stack()
            .flex_1()
            .child(selected("ui-ai-secrets", self.grants.len()))
            .child(ui::scroll(
                "ai-grants",
                list()
                    .when(secrets.is_empty(), |e| e.child(caption(t("ui-ai-secret-empty"))))
                    .children(secrets.iter().map(|r| {
                        check(
                            &r.id,
                            format!("{} · {} · {} {}", r.name, platform_label(r.platform), t("ui-ai-secret-vars"), r.vars.len()),
                            true,
                        )
                    })),
                ui::ScrollAxis::Vertical,
            ))
            .child(note("ui-ai-secret-grant-note"));
        let pair = || div().flex().gap(px(m.spacing[2]));
        stack()
            .gap(px(m.spacing[3]))
            .child(
                pair()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::text_input(&self.name, theme).label(t("ui-key-name")).build()),
                    )
                    .child(expires),
            )
            .child(tier)
            .child(desktop)
            .child(pair().child(scope).child(grants))
    }
    fn result(&self, key: &CreatedKey, theme: &Theme, cx: &Context<Self>) -> Div {
        let m = &theme.metrics;
        let mut body = div().debug_selector(|| "ai-key-created".into()).line_height(px(m.spacing[3])).child(
            div()
                .whitespace_nowrap()
                .font_family(theme.terminal_family.clone())
                .child(base::SelectableText::new("ai-created-key", key.secret.clone())),
        );
        for (index, title, value, label) in [
            (1usize, "ui-ai-config", key.mcp_config.as_ref(), "ui-ai-copy-config"),
            (2, "ui-ai-env", Some(&key.env_line), "ui-ai-copy-env"),
        ] {
            let Some(value) = value else {
                let server = self.model.servers();
                body = body.child(if server.mcp_enabled {
                    server.last_error.unwrap_or_else(|| t("ai-mcp-failed"))
                } else {
                    t("ui-ai-mcp-off")
                });
                continue;
            };
            body = body
                .child(div().mt(px(m.spacing[2])).mb(px(m.spacing[1])).child(t(title)))
                .child(
                    div()
                        .font_family(theme.terminal_family.clone())
                        .bg(theme.color(Field))
                        .p(px(m.spacing[2]))
                        .rounded(px(m.radius))
                        .child(value.clone()),
                )
                .child(
                    div().mt(px(m.spacing[1])).flex().justify_end().child(
                        ui::button(t(label), Secondary, Compact)
                            .id(("ai-copy", index))
                            .icon(Glyph::Copy)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(k) = &s.created
                                    && s.model.presented(s.ticket)
                                    && let Some(v) = if index == 1 { k.mcp_config.as_ref() } else { Some(&k.env_line) }
                                {
                                    copy(v.clone(), cx)
                                }
                            }))
                            .build(theme),
                    ),
                );
        }
        body
    }
}
impl Render for Sheet {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let closing = self.life.closing();
        let state = self.model.state();
        let preview = state.sheet == Some(AiSheet::SecretPreview);
        let theme = self.store.read(cx).theme();
        let (title, body, done) = if closing {
            ("ui-close", div(), true)
        } else if let Some(d) = &self.secret {
            (
                if preview {
                    "ui-ai-secret-preview"
                } else if d.id.is_some() {
                    "ui-ai-secret-edit"
                } else {
                    "ui-ai-secret-new"
                },
                d.form(&self.name, preview, theme, cx),
                false,
            )
        } else if let Some(key) = &self.created {
            ("ui-ai-created", self.result(key, theme, cx), true)
        } else if let Some(text) = &self.arguments {
            ("ui-ai-args", div().font_family(theme.terminal_family.clone()).child(text.clone()), true)
        } else {
            (if self.key.is_some() { "ui-ai-edit" } else { "ui-ai-new" }, self.form(theme, cx), false)
        };
        let m = &theme.metrics;
        let room = ui::dialog_room(w, theme).height - px(m.editor_footer_height + m.h56 + m.h44);
        let most = match () {
            () if done => room.min(px(m.h44 * 9.)),
            () if self.secret.is_some() => room.min(px(m.h44 * 12.)),
            () => room,
        };
        let fields = div()
            .debug_selector(|| "ai-fields".into())
            .max_h(most)
            .child(body)
            .when_some(state.error, |e, error| e.child(ui::error_text("ai-sheet-error", error, theme)));
        let fields = ui::scroll("ai-fields", fields, ui::ScrollAxis::Vertical);
        let fields = div()
            .when(self.created.is_some() && !closing, |e| {
                e.child(ui::error_text("ai-once", t("ui-ai-once"), theme).mb(px(theme.metrics.spacing[2])))
            })
            .child(fields);
        let actions = ui::actions_row(theme)
            .when(!done, |e| {
                e.child(
                    button("ai-cancel", "ui-cancel")
                        .disabled(state.saving)
                        .on_click(cx.listener(|s, _, w, cx| s.reply(false, w, cx)))
                        .build(theme),
                )
            })
            .child(
                ui::button(
                    t(if done {
                        "ui-done"
                    } else if preview {
                        "ui-continue"
                    } else if self.key.is_none() && self.secret.is_none() {
                        "ui-ai-new"
                    } else {
                        "ui-save"
                    }),
                    Primary,
                    Regular,
                )
                .id(if done {
                    "ai-done"
                } else if preview {
                    "ai-accept"
                } else {
                    "ai-save"
                })
                .disabled(closing || state.saving || !done && !self.valid(cx))
                .on_click(cx.listener(|s, _, w, cx| s.reply(true, w, cx)))
                .build(theme),
            );
        let dialog = ui::form_dialog(t(title), None, fields, actions, theme, cx.listener(|s, yes, w, cx| s.reply(*yes, w, cx)));
        let dialog = dialog.life(self.life);
        if self.secret.is_some() {
            dialog
        } else {
            dialog.width(24. * theme.metrics.spacing[6])
        }
    }
}
