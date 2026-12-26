//! Mirrors RokanViews/Overview/ActivityPanel.swift. Only mounted, visible panels acknowledge alerts.
use super::*;
use rokan_app::{
    activity::{ActivityEntry, ActivityKind as K},
    app::{AppPage, BootScreen},
    format::{DateStyle, display_date},
    sessions::SessionView,
};
fn status(kind: K) -> ui::Status {
    match kind {
        K::Connected | K::AlertCleared => ui::Status::Ok,
        K::Failed | K::Bell | K::AlertRaised | K::TransferFailed | K::ManagementFailed => ui::Status::Alert,
        _ => ui::Status::Offline,
    }
}

fn bell_session<'a>(entry: &ActivityEntry, store: &'a Store) -> Option<&'a SessionView> {
    if entry.kind != K::Bell {
        return None;
    }
    let id = entry.session.as_ref()?;
    store.sessions().sessions.iter().find(|s| &s.id == id)
}

fn bell_text(session: &SessionView) -> String {
    let host = session.name.clone();
    let name = if session.title.is_empty() || session.title == host {
        host
    } else {
        format!("{host} · {}", session.title)
    };
    arg("activity-bell", "name", name)
}

fn clock(at: i64) -> gpui_kit::SharedString {
    display_date(at, DateStyle::LogFile, Some(at)).into()
}

#[derive(IntoElement)]
pub(crate) struct Brief(pub Entity<Store>);
impl RenderOnce for Brief {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let time = self
            .0
            .read(cx)
            .activity()
            .latest
            .as_ref()
            .map(|e| e.at)
            .map(|at| w.use_keyed_state(("activity-time", at as u64), cx, |_, _| clock(at)).read(cx).clone());
        let s = self.0.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let log = s.activity();
        let count = log.entries.iter().filter(|e| e.alert).count();
        let transfers = s.features.transfers.read(cx);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(m.spacing[2]))
            .when_some(log.latest.as_ref().zip(time), |line, (e, time)| {
                let text = bell_session(e, s).map_or_else(|| e.text.clone(), bell_text);
                line.child(ui::status_dot("latest-status", status(e.kind), theme))
                    .child(div().flex_none().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(time))
                    .child(div().min_w_0().truncate().child(text))
            })
            .child(div().flex_1())
            .when(count > 0, |line| {
                line.child(
                    div()
                        .debug_selector(|| "activity-alerts".into())
                        .flex_none()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextAlert))
                        .child(rokan_app::i18n::label_count("ui-activity-alerts-count".into(), count as u32)),
                )
            })
            .child(div().flex_none().w(px(m.separator)).h(px(m.spacing[3])).bg(theme.color(Separator)))
            .child(
                div()
                    .flex_none()
                    .font_weight(ui::SEMIBOLD)
                    .text_color(theme.color(TextEmphasis))
                    .child(t("ui-nav-transfers")),
            )
            .child(
                div()
                    .debug_selector(|| "overview-transfer-summary".into())
                    .min_w_0()
                    .truncate()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(transfers.header.overview_summary.clone()),
            )
    }
}

pub fn popover(store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|_| Activity::new(store, true)).into()
}
pub(super) struct Activity {
    store: Entity<Store>,
    bell: bool,
    pub(super) stacked: bool,
    times: std::collections::HashMap<i64, gpui_kit::SharedString>,
}
impl Activity {
    pub fn new(store: Entity<Store>, bell: bool) -> Self {
        Self {
            store,
            bell,
            stacked: false,
            times: Default::default(),
        }
    }
}
pub(super) fn readable(visible: bool, locked: bool, unread: u32) -> bool {
    visible && !locked && unread > 0
}
impl Render for Activity {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let motion = self.store.read(cx).theme().motion;
        let appear = self.bell.then(|| ui::motion::popover(&"bell".into(), true, motion, w, cx));
        let s = self.store.read(cx);
        let log = s.activity();
        let theme = s.theme();
        let m = &theme.metrics;
        let visible = w.visibility().is_visible() && s.boot().screen == BootScreen::Shell && (self.bell || s.boot().page == AppPage::Overview);
        if readable(visible, s.boot().lock.locked, log.unread_alerts) {
            s.core().activity().seen()
        }
        let count = log.entries.iter().filter(|e| e.alert).count();
        let mut alerts = ui::Choice::new(t("ui-activity-alerts-only"));
        if count > 0 {
            alerts = alerts.detail(count.to_string())
        }
        let activity = s.core().activity();
        let filter = ui::seg_control(
            "activity-filter",
            vec![ui::Choice::new(t("ui-activity-all")), alerts],
            log.alerts_only as usize,
            ui::ControlSize::Compact,
            theme,
            move |i, _, _| activity.set_alerts_only(*i == 1),
        );
        let filter = filter.when(self.stacked, |e| e.mr(px(m.h56)));
        let mut panel = div().size_full().flex().flex_col().overflow_hidden().bg(theme.color(Panel)).child(
            ui::panel_header(theme)
                .child(
                    div()
                        .flex_1()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextSecondary))
                        .child(t("ui-panel-activity")),
                )
                .child(filter),
        );
        if let Some(p) = appear {
            panel = panel
                .debug_selector(|| "bell-activity".into())
                .rounded(px(m.radius_panel))
                .opacity(p.opacity)
                .when(p.scale < 1., |e| {
                    e.top(px(p.offset)).w(px(m.sheet_width * 0.6 * p.scale)).h(px(m.bottom_height * 1.5 * p.scale))
                });
        }
        if log.entries.is_empty() {
            return panel.child(
                ui::empty_state(
                    None,
                    t(if log.alerts_only { "ui-activity-no-alerts" } else { "ui-activity-empty" }),
                    None,
                    theme,
                )
                .size_full(),
            );
        }
        if self.times.len() > log.entries.len() * 2 {
            self.times.clear()
        }
        let rows = log.entries.iter().map(|e| {
            let status = status(e.kind);
            let time = self.times.entry(e.at).or_insert_with(|| clock(e.at)).clone();
            if let Some(session) = bell_session(e, s) {
                let id = session.id.clone();
                let text = bell_text(session);
                let core = s.core().clone();
                let row = ui::list_row("row", time, status, text.clone(), t("ui-activity-view-session"), theme).w_full();
                return ui::control(("activity-session", e.id as usize), text, theme)
                    .w_full()
                    .child(row)
                    .on_click(move |_, _, _| {
                        core.sessions().focus(id.clone());
                        core.navigate(AppPage::Terminal)
                    })
                    .into_any_element();
            }
            let detail = if e.kind == K::Bell && e.connection.is_none() {
                t("session-local")
            } else {
                e.detail.clone()
            };
            ui::list_row(("activity", e.id as usize), time, status, e.text.clone(), detail, theme).into_any_element()
        });
        panel.child(ui::scroll("activity-log", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical).children(rows))
    }
}
