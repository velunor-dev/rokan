//! Mirrors Settings/KeyDetail.swift. A deploy target is valid only while both
//! its connection and destination still occur in the current snapshot.
use super::security::*;
use crate::{bridge::Store, theme::ThemeColorName::*, ui::*};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, div, prelude::*, px};
use rokan_app::{
    deployments::{DeploymentAction, RevokeAction},
    i18n::t,
};
pub fn section(store: &Entity<Store>, window: &mut Window, cx: &mut App) -> AnyElement {
    mount(Page::Detail, store, window, cx).into_any_element()
}
impl Vault {
    pub(super) fn detail(&self, progress: [motion::Expansion; 5], cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let theme = store.theme();
        let data = store.keys();
        let Some(key) = &data.selected else { return div() };
        let busy = self.busy || data.busy;
        let copy = key.public_key.clone();
        let m = &theme.metrics;
        let mut body = vstack(m.spacing[4]).child(
            hstack(theme.metrics.spacing[1])
                .child(crate::icons::icon(rokan_app::icons::Icon::Key, px(m.icon), theme.color(TextSecondary)))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(theme.color(TextEmphasis))
                        .text_size(px(m.title))
                        .font_weight(SEMIBOLD)
                        .child(key.name.clone()),
                )
                .child(
                    icon_button(t("ui-hosts-refresh"), rokan_app::icons::Icon::ArrowClockwise, IconButtonSize::Toolbar)
                        .animate_icon()
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.run(w, cx, async |core| {
                                core.keys().reload().await?;
                                Ok(Next::Close)
                            })
                        }))
                        .build(theme),
                )
                .when_some(data.keys.iter().find(|r| r.id == key.id), |e, info| e.child(self.more(info, &cx.entity(), cx))),
        );
        let block = |i: usize, title: &'static str, content: Div| {
            let open = !self.collapsed[i];
            let trigger = disclosure(title, t(title), open)
                .caret(m.caption, TextSecondary)
                .build(theme)
                .w_full()
                .h(px(m.h32))
                .px(px(m.spacing[2]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .gap(px(m.spacing[1]))
                .child(div().flex_1().child(t(title)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.collapsed[i] = open;
                    cx.notify()
                }));
            div().flex().flex_col().child(trigger).when(progress[i].shown(), |e| {
                e.child(progress[i].body(("key-block", i), content.px(px(m.spacing[2])).opacity(progress[i].progress)))
            })
        };
        let opacity = |index: usize, i: usize, n: usize| progress[index].row(i, n);
        if let Some(info) = data.keys.iter().find(|v| v.id == key.id) {
            let users = if key.used_by.is_empty() { t("ui-key-unused") } else { key.used_by.join(", ") };
            let values = [
                ("ui-key-algorithm", info.kind.clone()),
                ("ui-key-source", info.source.clone()),
                ("ui-key-used-by", users),
                ("ui-key-created", info.created.clone()),
                ("ui-key-private", t("ui-key-no-export")),
            ];
            let lines = vstack(theme.metrics.spacing[2]).children(values.into_iter().enumerate().map(|(i, (id, text))| {
                div()
                    .debug_selector(|| id.into())
                    .opacity(opacity(0, i, 5))
                    .child(key_value_line(id, t(id), text, false, theme))
            }));
            body = body.child(block(0, "ui-keys-tab", lines));
        }
        body = body.child(block(
            1,
            "ui-key-public",
            vstack(theme.metrics.spacing[2])
                .items_start()
                .child(
                    div()
                        .w_full()
                        .id("key-public")
                        .debug_selector(|| "key-public".into())
                        .bg(theme.color(Field))
                        .p(px(m.spacing[2]))
                        .rounded(px(m.radius))
                        .font_family(theme.terminal_family.clone())
                        .child(gpui_kit::base::SelectableText::new("public-key", copy.clone())),
                )
                .child(
                    button(t("ui-key-copy"), ButtonKind::Secondary, ControlSize::Regular)
                        .id("key-copy")
                        .icon(rokan_app::icons::Icon::Copy)
                        .on_click(move |_, _, cx| clipboard::copy(copy.clone(), cx))
                        .build(theme),
                ),
        ));
        let selected = self
            .target
            .as_ref()
            .and_then(|a| data.targets.iter().position(|b| a.connection == b.connection && a.target == b.target));
        let mut choices = vec![Choice::new(t("ui-key-deploy-target")).disabled(true)];
        choices.extend(data.targets.iter().map(|d| Choice::new(format!("{} · {}", d.name, d.target)).disabled(busy)));
        let key_id = key.id.clone();
        let target = selected.map(|i| data.targets[i].clone());
        let options = data.targets.clone();
        body = body.child(block(
            2,
            "ui-key-deploy-target",
            hstack(m.spacing[2])
                .flex_wrap()
                .child(dropdown(
                    t("ui-key-deploy-target"),
                    choices,
                    selected.map_or(0, |i| i + 1),
                    theme,
                    cx.listener(move |s, index: &usize, _, cx| {
                        s.target = index.checked_sub(1).and_then(|i| options.get(i).cloned());
                        cx.notify()
                    }),
                ))
                .child(
                    button(t("ui-key-deploy"), ButtonKind::Secondary, ControlSize::Regular)
                        .id("key-deploy")
                        .disabled(target.is_none() || busy)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let Some(target) = target.clone() else { return };
                            let id = key_id.clone();
                            s.run(w, cx, async move |core| {
                                core.keys().deploy(id, target.connection, target.target).await?;
                                Ok(Next::Close)
                            })
                        }))
                        .build(theme),
                ),
        ));
        let mut deployments = vstack(theme.metrics.spacing[2]);
        for (index, deployment) in key.deployments.iter().enumerate() {
            let status = &deployment.status;
            let color = crate::editor::outcome_color(status.outcome);
            let mut buttons = div().flex().flex_col().gap(px(m.spacing[1]));
            if let Some(action) = status.action {
                let title = match action {
                    DeploymentAction::Resume => "ui-deploy-resume",
                    DeploymentAction::Verify => "ui-deploy-verify",
                    DeploymentAction::Redeploy => "ui-deploy-redeploy",
                };
                let id = deployment.id.clone();
                buttons = buttons.child(
                    button(t(title), ButtonKind::Secondary, ControlSize::Compact)
                        .disabled(busy)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let id = id.clone();
                            s.run(w, cx, async move |core| {
                                core.keys().deployment_action(id, action).await?;
                                Ok(Next::Close)
                            })
                        }))
                        .build(theme),
                );
            }
            if let Some(action) = status.revoke_action {
                let id = deployment.id.clone();
                let connection = deployment.connection.clone();
                let label = format!("{} · {}", deployment.name, deployment.target);
                buttons = buttons.child(
                    button(
                        t(if action == RevokeAction::Resume {
                            "ui-deploy-revoke-resume"
                        } else {
                            "ui-deploy-revoke"
                        }),
                        ButtonKind::Danger,
                        ControlSize::Compact,
                    )
                    .disabled(busy)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let step = s.store.read(cx).core().begin_revoke(connection.clone(), id.clone(), label.clone());
                        s.revoke(step, w, cx);
                    }))
                    .build(theme),
                );
            }
            let details = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(m.spacing[1]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextSecondary))
                .child(
                    hstack(m.spacing[2])
                        .text_size(px(m.body))
                        .child(
                            div()
                                .debug_selector(|| format!("deployment-name-{index}"))
                                .flex_none()
                                .max_w(gpui_kit::relative(0.5))
                                .truncate()
                                .text_color(theme.color(TextEmphasis))
                                .child(deployment.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_middle()
                                .font_family(theme.terminal_family.clone())
                                .child(deployment.target.clone()),
                        ),
                )
                .child(
                    hstack(m.spacing[2])
                        .flex_wrap()
                        .text_color(theme.color(color))
                        .child(status.write.clone())
                        .child(status.verify.clone()),
                )
                .when_some(status.revoke.clone(), |e, text| e.child(div().text_color(theme.color(color)).child(text)))
                .children(status.revoke_notes.iter().cloned())
                .children(status.detail.clone())
                .child(div().text_color(theme.color(TextTertiary)).child(deployment.updated.clone()));
            deployments = deployments.child(
                hstack(m.spacing[2])
                    .items_start()
                    .opacity(opacity(3, index, key.deployments.len()))
                    .id(gpui_kit::SharedString::from(deployment.id.clone()))
                    .child(details)
                    .when(status.action.is_some() || status.revoke_action.is_some(), |e| e.child(buttons)),
            );
        }
        if !key.deployments.is_empty() {
            body = body.child(block(3, "ui-key-deployments", deployments))
        }
        let count = data.records.iter().filter(|r| r.key == key.id).count();
        if count > 0 {
            let records = vstack(theme.metrics.spacing[2]).children(data.records.iter().filter(|r| r.key == key.id).enumerate().map(|(i, r)| {
                hstack(theme.metrics.spacing[1])
                    .opacity(opacity(4, i, count))
                    .text_size(px(m.caption))
                    .when(r.failed, |e| e.text_color(theme.color(TextAlert)))
                    .child(r.time.clone())
                    .child(r.text.clone())
            }));
            body = body.child(block(4, "ui-keys-records", records));
        }
        body
    }
}
