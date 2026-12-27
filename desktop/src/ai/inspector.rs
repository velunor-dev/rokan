//! Mirrors AiInspector in RokanViews/Ai/AiPage.swift.
use super::*;
struct Inspector(Entity<Store>, Option<KeyRow>, Option<PlatformSecretRow>);
pub(super) fn view(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        observe(&store, cx);
        Inspector(store, None, None)
    })
    .into()
}
impl Render for Inspector {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.0.read(cx);
        let secrets = store.features.ai.read(cx).state.section == AiSection::Secrets;
        let motion = store.theme().motion;
        let ids = if secrets {
            ["ui-ai-secret-vars", "ui-ai-secret-note", "ui-ai-secret-keys"]
        } else {
            ["ui-ai-details", "ui-ai-tier", "ui-ai-scope"]
        };
        let groups = ids.map(|id| ui::DetailGroup::new(id, motion, w, cx));
        if secrets && groups[0].expanded {
            let feature = self.0.read(cx).features.ai.clone();
            w.use_keyed_state("ai-secret-disclosure", cx, |_, cx| {
                cx.on_release(move |_: &mut (), cx| feature.update(cx, |s, cx| s.hide(cx))).detach()
            });
        }
        if secrets {
            crate::dock::keep(&mut self.2, self.0.read(cx).features.ai.read(cx).state.selected_secret.as_ref());
            return self.2.as_ref().map_or_else(div, |row| secrets::inspector(row, &self.0, groups, cx));
        }
        let s = self.0.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let ai = s.features.ai.read(cx);
        crate::dock::keep(&mut self.1, ai.state.selected.as_ref());
        let Some(r) = &self.1 else { return div() };
        let names = keys::Names::new(s);
        let members = names.members(&r.scope);
        let store = self.0.clone();
        let key = r.clone();
        let model = ai.model.clone();
        let id = r.id.clone();
        let top = line(theme)
            .h(px(m.h44))
            .pr(px(m.h32 + m.spacing[1]))
            .child(icon(Glyph::Key, px(m.icon), theme.color(Icon)))
            .child(cell(r.name.clone()).text_size(px(m.title)).font_weight(ui::SEMIBOLD))
            .when(r.paused && r.revoked_at.is_none(), |e| {
                e.child(
                    button("ai-enable", "ui-cloud-key-enable")
                        .disabled(ai.state.saving)
                        .on_click(move |_, _, cx| run(model.enable_key(Some(id.clone())), cx))
                        .build(theme),
                )
            })
            .when(r.revoked_at.is_none(), |e| {
                e.child(
                    ui::icon_button(t("ui-menu-edit"), Glyph::PencilSimple, ui::IconButtonSize::Inline)
                        .on_click(move |_, w, cx| sheets::edit(store.clone(), Some(key.clone()), w, cx))
                        .build(theme),
                )
            });
        let [details, tier, scope] = groups;
        let validity = keys::validity(r);
        let values = div().child(
            div().debug_selector(|| "ai-details-body".into()).children(
                [
                    ("ui-key-created", date(r.created_at)),
                    ("ui-ai-count", ai.history.count(&r.id).to_string()),
                    ("ui-ai-expires", validity.text),
                    ("ui-ai-key", r.prefix.clone()),
                ]
                .into_iter()
                .map(|(k, v)| {
                    ui::key_value_line(k, t(k), v, k == "ui-ai-key", theme)
                        .when(k == "ui-ai-expires" && validity.expired, |e| e.text_color(theme.color(TextAlert)))
                }),
            ),
        );
        let clipped = |text: String, ink| ui::clipped("text", text, theme).flex_1().min_w_0().text_color(theme.color(ink));
        let levels = [("ui-ai-tier", tier_label(r.tier)), ("ai-desktop", desktop_label(r.desktop))].map(|(id, level)| {
            let title = t(id);
            line(theme)
                .id(id)
                .role(gpui_kit::Role::ListItem)
                .aria_label(format!("{title} {level}"))
                .h(px(m.h28))
                .child(clipped(title, TextTertiary))
                .child(ui::mark(level, theme))
        });
        let abilities = key_abilities(r.tier, r.desktop).into_iter().enumerate().map(|(i, ability)| {
            let (glyph, mark, ink, spoken) = if ability.allowed {
                (Glyph::Check, StatusOk, Text, ability.text.clone())
            } else {
                let refused = desktop_label(DesktopTier::None);
                (Glyph::X, TextTertiary, TextTertiary, format!("{} · {refused}", ability.text))
            };
            line(theme)
                .id(("ai-ability", i))
                .role(gpui_kit::Role::ListItem)
                .aria_label(spoken)
                .h(px(m.h28))
                .gap(px(m.spacing[1]))
                .child(icon(glyph, px(m.icon_small), theme.color(mark)))
                .child(clipped(ability.text, ink))
        });
        let permissions = div().children(levels).children(abilities).when(r.tier == Tier::Full, |e| {
            e.child(ui::warning_text("ai-run-warning", keys::warning(&members), theme).p(px(m.spacing[2])))
        });
        let mut list = div();
        if let Scope::Groups { ids } = &r.scope {
            list = list.children(ids.iter().map(|id| line(theme).child(names.group(id))))
        }
        list = list.children(members.into_iter().map(|h| {
            line(theme)
                .id(h.id.clone())
                .h(px(m.h28))
                .child(ui::status_dot("status", if h.connected { ui::Status::Ok } else { ui::Status::Offline }, theme))
                .child(cell(h.name.clone()))
                .child(div().text_color(theme.color(TextSecondary)).child(h.user.clone()))
        }));
        list = match &r.scope {
            Scope::Groups { ids } => list.child(div().p(px(m.spacing[2])).text_color(theme.color(TextTertiary)).child(t(if ids.len() == 1 {
                "ui-ai-group-note"
            } else {
                "ui-ai-groups-note"
            }))),
            Scope::Connections { ids } => list.children(ids.iter().filter(|id| !names.hosts.contains_key(*id)).map(|id| line(theme).child(id.clone()))),
        };
        column(theme).child(top).child(
            ui::scroll("ai-inspector", div().debug_selector(|| "ai-inspector".into()), ui::ScrollAxis::Vertical)
                .edge_fade(Panel, theme)
                .bg(theme.color(Panel))
                .flex_1()
                .child(details.render(t("ui-ai-details"), None, values, theme))
                .child(tier.flush().render(t("ui-ai-tier"), None, permissions, theme))
                .child(scope.flush().render(t("ui-ai-scope"), None, list, theme)),
        )
    }
}
