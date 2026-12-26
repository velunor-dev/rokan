//! Heights, width, section order and eight-row cap mirror TrayPanel.swift.
//! Recheck the live quit and lock state at dispatch, including after a popup loses focus.
use super::*;
use crate::icons::icon;
use rokan_app::{
    app::AppPage,
    forwards::ForwardState,
    icons::Icon as Glyph,
    transfers::TransferDirection,
    tray::{TrayDot, TrayForwardAction, TraySnapshot},
};

const LIMIT: usize = 8;
pub(super) fn row(theme: &Theme, height: f32) -> Div {
    let m = &theme.metrics;
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(m.spacing[2]))
        .px(px(m.spacing[3]))
        .h(px(height))
        .font_features(ui::numeric())
}
pub(super) fn separator(theme: &Theme) -> Div {
    div().flex_none().h(px(theme.metrics.separator)).bg(theme.color(Separator))
}
fn heading(key: &str, theme: &Theme) -> Div {
    row(theme, theme.metrics.h24).map(ui::heading(theme)).child(t(key))
}
pub(super) fn dot(color: ThemeColorName, theme: &Theme) -> Div {
    div().flex_none().size(px(theme.metrics.spacing[2])).rounded_full().bg(theme.color(color))
}
pub(super) fn title(name: String) -> Div {
    div().flex_1().min_w_0().truncate().child(name)
}
fn more(count: usize, page: AppPage, theme: &Theme, cx: &Context<Panel>) -> Option<impl IntoElement + use<>> {
    (count > LIMIT).then(|| {
        ui::button(
            label_count("ui-tray-more".into(), (count - LIMIT) as u32),
            ButtonKind::Text,
            ControlSize::Compact,
        )
        .id(("more", page as usize))
        .on_click(cx.listener(move |s, _, w, cx| s.open(Some(page), w, cx)))
        .build(theme)
    })
}

impl Panel {
    pub(super) fn contents(&self, snapshot: TraySnapshot, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let core = store.core();
        let theme = store.theme();
        let m = &theme.metrics;
        let locked = snapshot.icon == TrayIcon::Locked;
        let password = store.boot().lock.password;
        let mut header = row(theme, m.h36).child(
            div()
                .font_weight(FontWeight::BOLD)
                .child(t(if locked { "ui-lock-title" } else { "ui-tray-label" })),
        );
        if !locked {
            let connected = snapshot.sessions.iter().filter(|s| !s.local && s.status == TrayDot::Connected).count();
            header = header
                .child(
                    title(label_count("ui-tray-sessions".into(), connected as u32))
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextSecondary)),
                )
                .child(
                    ui::icon_button(
                        t(if password { "ui-action-lock" } else { "ui-tray-lock-disabled" }),
                        Glyph::Lock,
                        ui::IconButtonSize::Inline,
                    )
                    .state(state(!password))
                    .on_click(cx.listener(|s, _, w, cx| {
                        if !s.allowed(cx) {
                            return;
                        }
                        let core = s.store.read(cx).core().clone();
                        s.dismiss(w);
                        cx.spawn(async move |_, _| core.lock().await).detach();
                    }))
                    .build(theme),
                );
        }
        let mut body = div()
            .debug_selector(|| "tray-panel".into())
            .flex()
            .flex_col()
            .min_h_0()
            .child(header)
            .child(separator(theme));
        if !locked {
            let mut sections = ui::scroll("tray-sections", div(), ui::ScrollAxis::Vertical).min_h_0().py(px(m.spacing[1]));
            if !snapshot.sessions.is_empty() {
                sections = sections.child(heading("ui-sidebar-sessions", theme));
                for r in snapshot.sessions.iter().take(LIMIT) {
                    let id = r.id.clone();
                    let name = r.title.as_ref().unwrap_or(&r.name);
                    let color = if r.attention || r.status == TrayDot::Failed {
                        StatusAlert
                    } else if r.status == TrayDot::Connected {
                        StatusOk
                    } else {
                        TextTertiary
                    };
                    let status = match r.status {
                        TrayDot::Failed => "ui-failed",
                        _ if r.attention => "ui-tray-notification",
                        TrayDot::Connecting => "session-status-connecting",
                        TrayDot::Reconnecting => "ui-tray-reconnecting",
                        TrayDot::Disconnected => "ui-tray-disconnected",
                        TrayDot::Connected => "ui-host-status-connected",
                    };
                    let line = row(theme, m.h28)
                        .w_full()
                        .when(r.local, |e| e.child(icon(Glyph::TerminalWindow, px(m.icon_small), theme.color(Icon))))
                        .when(!r.local, |e| {
                            e.child(dot(color, theme).when(r.status == TrayDot::Disconnected, |e| {
                                e.bg(gpui_kit::transparent_black()).border(px(m.separator)).border_color(theme.color(color))
                            }))
                        })
                        .child(title(name.clone()))
                        .when(r.attention && r.status != TrayDot::Failed, |e| {
                            e.child(icon(Glyph::Bell, px(m.icon_small), theme.color(StatusAlert)))
                        })
                        .child(
                            div()
                                .truncate()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextSecondary))
                                .child(r.name.clone()),
                        );
                    sections = sections.child(
                        ui::control(id.clone(), format!("{name}, {}, {}", r.name, t(status)), theme)
                            .w_full()
                            .child(line)
                            .hover(|e| e.bg(theme.color(HoverRow)))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.allowed(cx) {
                                    s.store.read(cx).core().sessions().focus(id.clone());
                                    s.open(Some(AppPage::Terminal), w, cx)
                                }
                            })),
                    );
                }
                sections = sections.children(more(snapshot.sessions.len(), AppPage::Terminal, theme, cx));
            }
            if !snapshot.forwards.is_empty() {
                sections = sections
                    .when(!snapshot.sessions.is_empty(), |e| e.child(separator(theme)))
                    .child(heading("ui-nav-forwards", theme));
                for r in snapshot.forwards.iter().take(LIMIT) {
                    let id = r.id.clone();
                    let name = if r.name.is_empty() {
                        core.forwards().address(id.clone())
                    } else {
                        r.name.clone()
                    };
                    let change = cx.listener(move |s, on: &bool, _, cx| {
                        let forwards = s.store.read(cx).core().forwards();
                        let (id, on) = (id.clone(), *on);
                        s.run(
                            id.clone(),
                            on,
                            async move {
                                if on {
                                    forwards.start(id).await
                                } else {
                                    forwards.stop(id).await;
                                    Ok(())
                                }
                            },
                            cx,
                        );
                    });
                    let pending = self.pending.get(&r.id);
                    let toggle = ui::toggle(
                        name.clone(),
                        pending.copied().unwrap_or(r.action == Some(TrayForwardAction::Stop)),
                        state(pending.is_some() || r.action.is_none()),
                        theme,
                    )
                    .on_change(move |on, _, w, cx| change(&on, w, cx));
                    sections = sections.child(
                        row(theme, m.h28)
                            .text_size(px(m.caption))
                            .child(title(name))
                            .when(r.state == ForwardState::Failed, |e| e.child(t("ui-failed")))
                            .child(toggle),
                    );
                }
                sections = sections.children(more(snapshot.forwards.len(), AppPage::Forwards, theme, cx));
            }
            let empty = snapshot.sessions.is_empty() && snapshot.forwards.is_empty();
            if snapshot.counts.transfers > 0 {
                sections = sections.when(!empty, |e| e.child(separator(theme))).child(heading("ui-nav-transfers", theme));
                for r in snapshot.transfers.iter().take(LIMIT) {
                    let glyph = if r.direction == TransferDirection::Download {
                        Glyph::ArrowLineDown
                    } else {
                        Glyph::ArrowLineUp
                    };
                    let mut detail = r.speed.clone();
                    if let Some(n) = r.percent {
                        detail = if detail.is_empty() { format!("{n}%") } else { format!("{n}% · {detail}") };
                    }
                    let line = row(theme, m.h28)
                        .relative()
                        .w_full()
                        .when_some(r.percent, |e, n| {
                            e.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top_0()
                                    .h_full()
                                    .w(gpui_kit::relative(n as f32 / 100.))
                                    .bg(theme.color(Text).opacity(0.08)),
                            )
                        })
                        .child(icon(glyph, px(m.icon_small), theme.color(Icon)))
                        .child(title(r.name.clone()))
                        .child(detail.clone());
                    sections = sections.child(
                        ui::control(r.id.clone(), format!("{} {detail}", r.name), theme)
                            .w_full()
                            .hover(|e| e.bg(theme.color(HoverRow)))
                            .child(line)
                            .on_click(cx.listener(|s, _, w, cx| s.open(Some(AppPage::Transfers), w, cx))),
                    );
                }
                sections = sections.children(more(snapshot.transfers.len(), AppPage::Transfers, theme, cx));
            } else if empty {
                sections = sections.child(row(theme, m.h28).text_color(theme.color(TextSecondary)).child(t("ui-tray-idle")))
            }
            let ai = core.ai();
            let servers = ai.servers();
            let port = servers.mcp_port;
            let change = cx.listener(move |s, on: &bool, _, cx| {
                let ai = s.store.read(cx).core().ai();
                let on = *on;
                s.run("mcp".into(), on, async move { ai.set_mcp(on, port).await }, cx)
            });
            let toggle = ui::toggle(
                t("ui-ai-mcp"),
                self.pending.get("mcp").copied().unwrap_or(servers.mcp_enabled),
                state(self.pending.contains_key("mcp")),
                theme,
            )
            .on_change(move |on, _, w, cx| change(&on, w, cx));
            sections = sections
                .child(separator(theme))
                .child(
                    row(theme, m.h32)
                        .child(title(t("ui-ai-mcp")))
                        .child(
                            div()
                                .text_size(px(m.caption))
                                .text_color(theme.color(TextSecondary))
                                .child(label_count("ui-tray-today".into(), ai.calls_today())),
                        )
                        .child(toggle),
                )
                .when_some(self.error.clone().or(servers.last_error), |e, msg| {
                    e.child(ui::error_text("tray-error", msg, theme))
                });
            body = body.child(sections).child(separator(theme));
        }
        body.child(
            div()
                .flex_none()
                .flex()
                .gap(px(m.spacing[1]))
                .p(px(m.spacing[2]))
                .child(
                    ui::button(t("ui-tray-open"), ButtonKind::Secondary, ControlSize::Compact)
                        .id("tray-open")
                        .on_click(cx.listener(|s, _, w, cx| s.open(None, w, cx)))
                        .build(theme)
                        .flex_1(),
                )
                .child(
                    ui::button(t("ui-tray-quit"), ButtonKind::Text, ControlSize::Compact)
                        .id("tray-quit")
                        .on_click(cx.listener(|s, _, w, cx| {
                            if !s.store.read(cx).core().tray().quit_pending() {
                                s.dispatch(w, cx, crate::quit::request)
                            }
                        }))
                        .build(theme),
                ),
        )
    }
}
