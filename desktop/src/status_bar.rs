//! Mirrors RokanViews/StatusBar.swift items and RokanViews/Ai/AiPage.swift active keys.
use crate::{bridge::Store, theme::ThemeColorName::*, ui};
use gpui_kit::{Context, Entity, Window, div, prelude::*, px};
use rokan_app::{
    diag::log_verbose,
    i18n::{label_args, t},
};

pub struct StatusBar(pub Entity<Store>);
impl StatusBar {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store.read(cx).features.transfers.clone(), |_, _, cx| cx.notify()).detach();
        cx.observe(&store.read(cx).features.forwards.clone(), |_, _, cx| cx.notify()).detach();
        cx.observe(&store.read(cx).pulse(rokan_app::app::ModelId::Ai).clone(), |s, _, cx| {
            if s.0.read(cx).boot().page == rokan_app::app::AppPage::Ai {
                cx.notify()
            }
        })
        .detach();
        Self(store)
    }
    pub fn counts(s: &Store) -> (u32, usize) {
        (s.sessions().connected_hosts, s.sessions().sessions.len())
    }
}
impl Render for StatusBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.0.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let (n, count) = Self::counts(s);
        let transfers = &s.features.transfers.read(cx).header;
        let forwards = s.features.forwards.read(cx).snapshot.running;
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(m.h24))
            .gap(px(m.spacing[1]))
            .px(px(m.spacing[2]))
            .bg(theme.color(Toolbar))
            .border_t(px(m.separator))
            .border_color(theme.color(Separator))
            .font_features(ui::numeric())
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .child(ui::status_dot(
                "sessions-status",
                if n == 0 { ui::Status::Offline } else { ui::Status::Ok },
                theme,
            ))
            .child(label_args(
                "ui-status-connected".into(),
                [("n".into(), n.to_string()), ("total".into(), s.hosts().total.to_string())].into(),
            ))
            .child(label_args("ui-status-sessions".into(), [("n".into(), count.to_string())].into()))
            .child(
                div()
                    .debug_selector(|| "status-forwards".into())
                    .child(crate::overview::arg("ui-status-forwards", "n", forwards.to_string())),
            )
            .when(!transfers.status_text.is_empty(), |e| {
                e.child(div().debug_selector(|| "status-transfers".into()).child(transfers.status_text.clone()))
            })
            .child(div().flex_1())
            .children(log_verbose().then(|| t("ui-log-active")))
            .when(s.boot().page == rokan_app::app::AppPage::Ai, |e| {
                let ai = s.core().ai();
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
                let keys = ai.catalog().keys.iter().filter(|key| key.active(now)).count();
                e.child(div().debug_selector(|| "ai-status".into()).child(label_args(
                    "ui-ai-status".into(),
                    [("keys".into(), keys.to_string()), ("calls".into(), ai.calls_today().to_string())].into(),
                )))
            })
            .child(format!("v{}", rokan_app::VERSION))
    }
}
