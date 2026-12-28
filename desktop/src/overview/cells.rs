//! Mirrors RokanViews/Overview/HostCells.swift and RokanViews/Terminal/PaneHeader.swift DotStyle.host.
use super::*;
use rokan_app::{
    hosts::{HostRow, HostStatus},
    i18n::{Arg, tf},
};
use ui::table_layout::Column;

pub(crate) fn dot(status: &HostStatus, theme: &Theme, w: &Window, diameter: f32) -> AnyElement {
    let state = match status {
        HostStatus::Connected { .. } => ui::Status::Ok,
        HostStatus::Idle => ui::Status::Offline,
        HostStatus::Connecting { .. } | HostStatus::Reconnecting { .. } | HostStatus::Background { reason: None, .. } => {
            return if ui::motion::active(w) {
                ui::spinner(theme).into_any_element()
            } else {
                icon(Glyph::Spinner, px(theme.metrics.icon_small), theme.color(Icon)).into_any_element()
            };
        }
        _ => ui::Status::Alert,
    };
    ui::status_dot("status", state, theme).size(px(diameter)).into_any_element()
}
pub(super) fn address(row: &HostRow) -> String {
    if row.user.is_empty() {
        row.host.clone()
    } else {
        format!("{}@{}", row.user, row.host)
    }
}
pub(super) fn text(row: &HostRow, id: &str) -> Option<String> {
    Some(match id {
        "name" => row.name.clone(),
        "host" => address(row),
        "user" => row.user.clone(),
        "port" => row.port.to_string(),
        "group" => row.group.clone(),
        "tags" => row.tags.join(" · "),
        "last_used" => row.last_used.clone(),
        "auth" => row.auth.clone(),
        "expires" => row.expires.as_ref()?.text.clone(),
        "status" => match row.status {
            HostStatus::Connected { .. } => t("ui-host-status-connected"),
            HostStatus::LoginFailed { .. } => t("ui-host-login-failed"),
            _ => row.status_text.clone(),
        },
        _ => return None,
    })
}
pub(crate) fn connection(status: &HostStatus) -> &'static str {
    match status {
        HostStatus::Idle => "ui-host-action-connect",
        HostStatus::Connected { .. } => "ui-nav-terminal",
        HostStatus::Connecting { .. } => "ui-cancel",
        HostStatus::Reconnecting { .. } => "ui-host-stop",
        HostStatus::LoginFailed { .. } => "ui-host-login-edit",
        HostStatus::Failed { .. } => "ui-retry",
        HostStatus::HostKey { .. } => "ui-host-key-review",
        HostStatus::Background { terminal: true, .. } => "ui-host-action-connect",
        HostStatus::Background { reason: None, .. } => "ui-cancel",
        HostStatus::Background { .. } => "ui-retry",
    }
}
pub(super) fn primary(row: &HostRow, s: &Store) -> Option<AnyElement> {
    let key = connection(&row.status);
    let id = row.id.clone();
    let a = s.overview.clone();
    let click = move |_: &gpui_kit::ClickEvent, w: &mut Window, cx: &mut App| {
        cx.stop_propagation();
        a.update(cx, |s, cx| s.connection(id.clone(), w, cx))
    };
    let theme = s.theme();
    Some(if matches!(row.status, HostStatus::Connected { .. }) {
        ui::icon_button(t(key), Glyph::TerminalWindow, ui::IconButtonSize::Inline)
            .on_click(click)
            .build(theme)
            .into_any_element()
    } else {
        let label = match row.status {
            HostStatus::Idle => theme.connect.clone(),
            _ => t(key).into(),
        };
        ui::button(label, ui::ButtonKind::Secondary, ui::ControlSize::Compact)
            .on_click(click)
            .build(theme)
            .into_any_element()
    })
}
pub(super) fn merged(row: &table::CachedRow, s: &Store, cx: &App) -> Option<Div> {
    let usage = s.features.monitor.read(cx).usage.get(&row.id);
    let (text, color) = match row.status {
        HostStatus::Idle if usage.is_none() => {
            let text = row.last_connection.get_or_init(|| {
                if row.last_used.is_empty() {
                    t("ui-host-never").into()
                } else {
                    tf("ui-host-last-connected", &[("when", Arg::Str(row.last_used.clone()))]).into()
                }
            });
            (text.clone(), TextTertiary)
        }
        HostStatus::Idle | HostStatus::Connected { .. } => {
            let u = usage.filter(|u| !u.failure.is_empty())?;
            (tf("ui-monitor-error-row", &[("reason", Arg::Str(u.failure.clone()))]).into(), TextAlert)
        }
        ref status => (
            row.status(),
            if matches!(
                status,
                HostStatus::Connecting { .. } | HostStatus::Reconnecting { .. } | HostStatus::Background { reason: None, .. }
            ) {
                StatusWarn
            } else {
                TextAlert
            },
        ),
    };
    Some(
        div()
            .debug_selector(|| "usage-merged".into())
            .flex_none()
            .truncate()
            .px(px(s.theme().metrics.spacing[1]))
            .text_color(s.theme().color(color))
            .child(text),
    )
}
pub(super) fn cell(
    (index, c): (usize, &Column),
    row: &std::rc::Rc<table::CachedRow>,
    s: &Store,
    show_actions: bool,
    tooltip: bool,
    batch: bool,
    (w, cx): (&Window, &App),
) -> Div {
    let theme = s.theme();
    let m = &theme.metrics;
    let line = div()
        .flex()
        .items_center()
        .w(px(c.width - if batch && c.id == "name" { m.h32 } else { 0. }))
        .h_full()
        .flex_none()
        .px(px(m.spacing[1]))
        .gap(px(m.spacing[1]))
        .truncate();
    match c.id.as_str() {
        "name" => line
            .when(matches!(row.status, HostStatus::Connected { .. }), |e| e.font_weight(ui::SEMIBOLD))
            .child(dot(&row.status, theme, w, m.spacing[1]))
            .child(ui::clipped(("cell", index), row.title(), theme).min_w_0()),
        "host" => line
            .font_family(theme.terminal_family.clone())
            .text_color(theme.color(TextSecondary))
            .child(ui::clipped(("cell", index), row.address(), theme).min_w_0()),
        "actions" => {
            let idle = matches!(row.status, HostStatus::Idle);
            let connected = matches!(row.status, HostStatus::Connected { .. });
            if batch && connected {
                return line;
            }
            let line = line.justify_end().gap_0().when(!connected, |e| e.children(primary(row, s)));
            line.when(!batch && (idle || connected), |e| {
                let actions = div().flex().when(connected, |e| {
                    let e = e.children(primary(row, s));
                    let file = row.clone();
                    e.child(
                        ui::icon_button(t("ui-panel-files"), Glyph::Folder, ui::IconButtonSize::Inline)
                            .id("host-files")
                            .look(ui::IconLook::Bare)
                            .on_click(move |_, w, cx| {
                                cx.stop_propagation();
                                w.dispatch_action(Box::new(crate::shortcuts::ShowFiles { connection: file.id.clone() }), cx)
                            })
                            .build(theme),
                    )
                });
                let menu = row.clone();
                let a = s.overview.clone();
                let actions = actions.child(
                    ui::icon_button(theme.more.clone(), Glyph::DotsThree, ui::IconButtonSize::Inline)
                        .id("more")
                        .look(ui::IconLook::Bare)
                        .on_click(move |e, _, cx| {
                            cx.stop_propagation();
                            a.update(cx, |s, cx| s.menu(vec![menu.id.clone()], e.position(), cx))
                        })
                        .build(theme),
                );
                e.child(ui::hover_actions(actions, show_actions, theme))
            })
        }
        "status" => line.text_color(theme.color(TextSecondary)).child(
            ui::clipped(("cell", index), row.status(), theme)
                .shown(text(row, "status").unwrap_or_default())
                .min_w_0(),
        ),
        "expires" => match &row.expires {
            Some(left) => line
                .font_features(ui::numeric())
                .text_color(theme.color(crate::costs::tone(left.tone)))
                .child(ui::clipped(("cell", index), left.text.clone(), theme).min_w_0()),
            None => line.text_color(theme.color(TextTertiary)).child("—"),
        },
        "tags" => line.children(row.tags.iter().map(|tag| ui::tag(tag.clone(), theme))),
        id => {
            if let Some(value) = text(row, id) {
                line.text_color(theme.color(TextSecondary))
                    .child(ui::clipped(("cell", index), value, theme).min_w_0())
            } else {
                let line = line.children(crate::monitor::cell(row, id, s, w, cx));
                if let Some(note) = crate::monitor::cell_tooltip(row, id, s, w, cx) {
                    let pin = (tooltip && id == "cpu").then(|| ui::pinned(note.clone(), theme));
                    div().child(ui::tooltip(gpui_kit::SharedString::from(c.id.clone()), note, line, theme).children(pin))
                } else {
                    line
                }
            }
        }
    }
}
