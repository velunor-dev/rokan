//! Mirrors AiNames, AiKeys and the service strip in RokanViews/Ai/AiPage.swift.
use super::*;
use rokan_app::batch::BatchTarget;
pub(super) struct Names {
    pub targets: Vec<BatchTarget>,
    pub groups: Vec<(String, String, Option<String>)>,
    pub hosts: HashMap<String, usize>,
}
impl Names {
    pub fn new(s: &Store) -> Self {
        let targets = s.core().hosts().command_targets();
        let hosts = targets.iter().enumerate().map(|(i, h)| (h.id.clone(), i)).collect();
        let paths = s.group_paths();
        let groups = s
            .hosts()
            .groups
            .iter()
            .zip(paths)
            .map(|(g, path)| (g.id.clone(), path, g.parent.clone()))
            .collect();
        Self { targets, groups, hosts }
    }
    pub fn host(&self, id: &str) -> String {
        self.hosts.get(id).map_or_else(|| id.into(), |&i| self.targets[i].name.clone())
    }
    pub fn group(&self, id: &str) -> String {
        self.groups.iter().find(|g| g.0 == id).map_or_else(|| id.into(), |g| g.1.clone())
    }
    pub fn members(&self, scope: &Scope) -> Vec<&BatchTarget> {
        match scope {
            Scope::Connections { ids } => ids.iter().filter_map(|id| self.hosts.get(id).map(|&i| &self.targets[i])).collect(),
            Scope::Groups { ids } => {
                let mut selected: HashSet<_> = ids.iter().collect();
                for (id, _, parent) in &self.groups {
                    if parent.as_ref().is_some_and(|p| selected.contains(p)) {
                        selected.insert(id);
                    }
                }
                self.targets
                    .iter()
                    .filter(|h| h.group.as_ref().is_some_and(|id| selected.contains(id)))
                    .collect()
            }
        }
    }
    pub fn summary(&self, scope: &Scope) -> String {
        let members = self.members(scope);
        let (ids, groups) = match scope {
            Scope::Connections { ids } => (ids, false),
            Scope::Groups { ids } => (ids, true),
        };
        let mut text = ids
            .first()
            .map(|id| if groups { self.group(id) } else { self.host(id) })
            .unwrap_or_else(|| "—".into());
        if ids.len() > 1 {
            text.push_str(&format!(" +{}", ids.len() - 1))
        }
        if groups {
            text.push_str(&format!(" · {}", arg("ui-panel-hosts-count", "n", members.len().to_string())))
        }
        if let Some(user) = common(&members) {
            text.push_str(" · ");
            text.push_str(user)
        }
        text
    }
}
fn common<'a>(members: &[&'a BatchTarget]) -> Option<&'a str> {
    let user = &members.first()?.user;
    (!user.is_empty() && members.iter().all(|h| &h.user == user)).then_some(user)
}
pub fn warning(members: &[&BatchTarget]) -> String {
    common(members).map_or_else(|| t("ui-ai-run"), |u| arg("ui-ai-run-as", "user", u.into()))
}
pub(super) fn validity(r: &KeyRow) -> KeyValidity {
    r.validity(now(), rokan_app::zone::local().as_ref(), &rokan_app::i18n::current())
}
pub fn new_key(store: Entity<Store>) -> ui::Button {
    button("ai-new", "ui-ai-new").on_click(move |_, w, cx| sheets::edit(store.clone(), None, w, cx))
}
pub fn mcp(ai: &AiStore, theme: &Theme) -> Div {
    let model = ai.model.clone();
    let server = &ai.servers;
    let port = server.mcp_port;
    let url = server.mcp_address.clone();
    let m = &theme.metrics;
    line(theme)
        .h(px(m.h44))
        .border_b(px(m.separator))
        .border_color(theme.color(Hairline))
        .child(ui::tooltip("ai-mcp-tip", t("ui-tip-mcp"), t("ui-ai-mcp"), theme).font_weight(ui::SEMIBOLD))
        .child(ui::toggle(t("ui-ai-mcp"), server.mcp_enabled, Normal, theme).on_change(move |v, _, _, cx| run(Some(model.configure_mcp(v, port)), cx)))
        .child(ui::status_dot(
            "mcp-status",
            if server.mcp_listening {
                ui::Status::Ok
            } else if server.mcp_enabled && server.last_error.is_some() {
                ui::Status::Warn
            } else {
                ui::Status::Offline
            },
            theme,
        ))
        .child(div().font_family(theme.terminal_family.clone()).child(url.clone()))
        .child(
            ui::icon_button(t("ui-menu-copy"), Glyph::Copy, ui::IconButtonSize::Inline)
                .on_click(move |_, _, cx| copy(url.clone(), cx))
                .build(theme),
        )
        .child(cell(t("ui-ai-local")).text_color(theme.color(TextTertiary)).text_size(px(m.caption)))
}
impl page::Page {
    pub fn includes(&self, key: &KeyRow) -> bool {
        self.filter == 0 || key.active(now()) == (self.filter == 1)
    }
    pub fn reconcile(&self, ai: &AiStore) {
        if ai.state.section != AiSection::Keys || ai.state.selected.as_ref().is_some_and(|r| self.includes(r)) {
            return;
        }
        let first = ai.catalog.keys.iter().find(|k| self.includes(k)).map(|k| k.id.clone());
        if first != ai.state.selection {
            ai.model.select_key(first)
        }
    }
    pub fn keys(&self, cx: &Context<Self>) -> Div {
        let s = self.store.read(cx);
        let theme = s.theme();
        let ai = s.features.ai.read(cx);
        let keys = &ai.catalog.keys;
        let names = Names::new(s);
        let count = keys.iter().filter(|k| k.active(now())).count();
        let totals = [keys.len(), count, keys.len() - count];
        let filters = ui::seg_control(
            "ai-state",
            ["ui-ai-all", "ui-ai-active", "ui-ai-inactive"]
                .into_iter()
                .enumerate()
                .map(|(i, k)| ui::Choice::new(t(k)).detail(totals[i].to_string()))
                .collect(),
            self.filter,
            Compact,
            theme,
            cx.listener(|s, n, _, cx| {
                s.filter = *n;
                s.reconcile(s.store.read(cx).features.ai.read(cx));
                cx.notify()
            }),
        );
        let top = header(ui::tooltip("ai-keys-tip", t("ui-tip-ai-key"), t("ui-ai-keys"), theme), theme)
            .child(filters)
            .child(div().flex_1())
            .child(new_key(self.store.clone()).icon(Glyph::Plus).build(theme));
        let m = &theme.metrics;
        let unit = m.spacing[6];
        let columns = |name: Div, tier: Div, scope: Div, expiry: Div, last: String, count: String| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .child(name.flex_1().min_w_0())
                .child(tier.w(px(unit * 4.)))
                .child(scope)
                .child(expiry.w(px(unit * 3.)).truncate())
                .child(div().w(px(unit * 3.)).truncate().child(last))
                .child(div().w(px(unit * 2.)).text_right().child(count))
        };
        let labels = ui::panel_table_row(true, false, theme)
            .text_color(theme.color(TextDisabled))
            .child(columns(
                div().child(t("ui-key-name")),
                div().child(t("ui-ai-tier")),
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(ui::tooltip("ai-scope-tip", t("ui-tip-ai-scope"), t("ui-ai-scope"), theme)),
                div().child(t("ui-ai-expires")),
                t("ui-ai-last"),
                t("ui-ai-count"),
            ))
            .child(div().w(px(unit * 2.)));
        let carried = keys.iter().any(|r| self.includes(r) && ai.state.selection.as_ref() == Some(&r.id));
        let rows = ui::scroll("ai-key-rows", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical).handle(&self.rows);
        let mut rows = ui::list_nav::roving(rows, &self.list, carried, ui::RowKind::Table, t("ui-ai-keys"))
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(Self::copy));
        for r in keys.iter().filter(|r| self.includes(r)) {
            let id = r.id.clone();
            let selected = ai.state.selection.as_ref() == Some(&id);
            let model = ai.model.clone();
            let store = self.store.clone();
            let key = r.clone();
            let select = id.clone();
            let validity = validity(r);
            let name = div()
                .flex()
                .gap(px(m.spacing[1]))
                .items_center()
                .child(ui::status_dot(
                    "status",
                    if validity.active { ui::Status::Ok } else { ui::Status::Offline },
                    theme,
                ))
                .child(div().min_w_0().truncate().child(r.name.clone()))
                .child(
                    div()
                        .flex_none()
                        .font_family(theme.terminal_family.clone())
                        .text_color(theme.color(TextTertiary))
                        .child(r.prefix.clone()),
                );
            let permission = tier_label(r.tier);
            let cols = columns(
                name,
                div().flex().items_center().child(ui::mark(permission.clone(), theme)),
                cell(names.summary(&r.scope)),
                div()
                    .text_color(theme.color(if validity.expired { TextAlert } else { TextSecondary }))
                    .child(validity.text),
                r.last_used_at.map_or_else(|| "—".into(), |ts| time(ts, false)),
                ai.history.count(&id).to_string(),
            );
            let main = ui::row_semantics(
                ui::list_nav::rove(ui::control("ai-key", format!("{} · {permission}", r.name), theme), selected, &self.list),
                selected,
                ui::RowKind::Table,
            )
            .flex_1()
            .min_w_0()
            .h(px(m.h32 - m.separator))
            .child(cols)
            .on_click(move |_, _, _| model.select_key(Some(select.clone())));
            let actions = div().w(px(unit * 2.)).flex().when(selected && r.revoked_at.is_none(), |e| {
                e.child(
                    ui::icon_button(t("ui-menu-edit"), Glyph::PencilSimple, ui::IconButtonSize::Inline)
                        .on_click(move |_, w, cx| sheets::edit(store.clone(), Some(key.clone()), w, cx))
                        .build(theme),
                )
                .child(
                    ui::icon_button(t("ui-ai-revoke"), Glyph::XCircle, ui::IconButtonSize::Inline)
                        .on_click(move |_, w, cx| prompt::ask(AiQuestion::Revoke { id: id.clone() }, w, cx).detach())
                        .build(theme),
                )
            });
            rows = rows.child(ui::panel_table_row(false, selected, theme).id(r.id.clone()).child(main).child(actions));
            for p in ai.catalog.pauses.iter().filter(|p| p.key_id == r.id && r.revoked_at.is_none()) {
                let host = names.host(&p.connection_id);
                let p = p.clone();
                rows = rows.child(
                    line(theme)
                        .id((gpui_kit::ElementId::from(r.id.clone()), p.connection_id.clone()))
                        .child(
                            ui::warning_text("ai-paused", format!("{} · {} · {}", t("ui-ai-paused"), r.name, host), theme)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            ui::button(t("ui-ai-resume"), Secondary, Compact)
                                .id("ai-resume")
                                .on_click(move |_, w, cx| {
                                    prompt::ask(
                                        AiQuestion::Resume {
                                            key: p.key_id.clone(),
                                            connection: p.connection_id.clone(),
                                            host: host.clone(),
                                        },
                                        w,
                                        cx,
                                    )
                                    .detach()
                                })
                                .build(theme),
                        ),
                )
            }
        }
        column(theme)
            .debug_selector(|| "ai-keys".into())
            .child(top)
            .child(mcp(ai, theme))
            .child(labels)
            .when(totals[self.filter] == 0, |e| e.child(line(theme).child(t("ui-ai-no-keys"))))
            .child(rows)
    }
}
