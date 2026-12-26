//! Mirrors PaneHeader.swift.
use super::page::*;
use crate::{icons::icon, theme::ThemeColorName};
use rokan_app::sessions::{SessionDot, bell_age};
pub(crate) fn dot(dot: SessionDot, theme: &Theme) -> AnyElement {
    let m = &theme.metrics;
    let circle = |color: ThemeColorName, filled| {
        let status = match color {
            StatusAlert => ui::Status::Alert,
            StatusOk => ui::Status::Ok,
            _ => ui::Status::Offline,
        };
        div()
            .id(("status", status as usize))
            .role(gpui_kit::Role::Image)
            .aria_label(theme.status_names[status as usize].clone())
            .size(px(m.spacing[2]))
            .flex_none()
            .rounded_full()
            .border(px(m.separator))
            .border_color(theme.color(color))
            .when(filled, |e| e.bg(theme.color(color)))
            .into_any_element()
    };
    let symbol = |g, c| icon(g, px(m.icon_small), theme.color(c)).into_any_element();
    match dot {
        SessionDot::Hidden => circle(TextTertiary, false),
        SessionDot::Busy => ui::spinner(theme).into_any_element(),
        SessionDot::Alert => circle(StatusAlert, true),
        SessionDot::Ended => circle(TextTertiary, true),
        SessionDot::Succeeded => symbol(Glyph::Check, StatusOk),
        SessionDot::Failed => symbol(Glyph::X, StatusAlert),
        SessionDot::Finished => symbol(Glyph::Check, TextTertiary),
        SessionDot::Output => circle(StatusOk, true),
        SessionDot::Quiet => circle(StatusOk, false),
    }
}
impl TerminalPage {
    pub(super) fn header(&self, tab: &TabView, s: &SessionView, width: f32, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let focused = tab.focused == s.id;
        let title = if focused { s.address.clone() } else { s.title.clone() };
        let local = s.target == SessionTarget::Local;
        let text = div()
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(dot(s.dot, theme))
            .when(local, |e| e.child(icon(Glyph::TerminalWindow, px(m.icon_small), theme.color(Icon))))
            .child(
                div()
                    .truncate()
                    .text_size(px(m.body))
                    .when(focused, |e| e.font_weight(crate::ui::SEMIBOLD))
                    .text_color(theme.color(if focused { TextEmphasis } else { TextSecondary }))
                    .child(title),
            )
            .when_some(s.cwd.clone(), |e, path| e.child(div().truncate().child(path)))
            .when_some(crate::monitor::latency(s, self.store.read(cx), cx), |e, text| {
                e.child(
                    div()
                        .debug_selector(|| "toolbar-latency".into())
                        .text_color(theme.color(TextTertiary))
                        .child(text),
                )
            })
            .when(!local && s.status == SessionStatus::Connected && !s.keeping, |e| {
                let help = s.keep_notice.as_ref().map_or_else(|| t("ui-keep-off-help"), |n| n.text.clone());
                e.child(ui::tooltip(
                    gpui_kit::SharedString::from(format!("keep-off-{}", s.id)),
                    help,
                    format!("· {}", t("ui-keep-off-short")),
                    theme,
                ))
            })
            .when_some(s.notice.as_ref(), |e, n| {
                e.child(div().text_color(theme.color(TextAlert)).child(bell_age(n.at)).child(ui::Clock(60)))
            })
            .when(s.interrupted, |e| {
                e.child(div().text_color(theme.color(StatusWarn)).child(t("ui-session-interrupted")))
            })
            .when_some(s.end_failure.clone().filter(|_| focused), |e, msg| {
                e.child(div().text_color(theme.color(TextAlert)).child(msg))
            });
        div()
            .id(gpui_kit::SharedString::from(s.id.clone()))
            .flex()
            .items_center()
            .flex_none()
            .h(px(m.h32))
            .px(px(m.spacing[1]))
            .gap(px(m.spacing[1]))
            .bg(theme.color(if focused { HoverRow } else { Panel }))
            .text_size(px(m.caption))
            .text_color(theme.color(TextTertiary))
            .when(focused, |e| {
                e.child(
                    div()
                        .w(px(m.accent_line))
                        .h(px(m.spacing[3]))
                        .bg(theme.color(if s.receiving { StatusWarn } else { ChartBlue })),
                )
            })
            .child(text)
            .child(self.toolbar(tab, s, width < m.h32 * 10., cx))
    }
}
