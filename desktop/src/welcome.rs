//! Mirrors RokanViews/WelcomeView.swift.
use crate::{bridge::Store, language_picker::LanguagePicker, shortcuts::OpenImporter, theme::ThemeColorName::*, ui::*};
use gpui_kit::{Context, Entity, FontWeight, Window, div, prelude::*, px};
use rokan_app::{
    app::AppError,
    backend::SourceKind,
    i18n::{label_count, t},
};
pub(crate) fn logo(side: f32) -> impl IntoElement + use<> {
    use std::sync::{Arc, LazyLock};
    static IMAGE: LazyLock<Arc<gpui_kit::Image>> = LazyLock::new(|| {
        Arc::new(gpui_kit::Image::from_bytes(
            gpui_kit::ImageFormat::Png,
            include_bytes!("../../apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon_128x128.png").to_vec(),
        ))
    });
    gpui_kit::img(IMAGE.clone()).size(px(side))
}
pub struct WelcomeView {
    store: Entity<Store>,
    error: crate::lock::Failure,
}
impl WelcomeView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let importer = store.read(cx).core().import();
        let mut view = Self {
            store,
            error: Default::default(),
        };
        view.run(async move { importer.begin().await }, cx);
        view
    }
    fn run(&mut self, task: impl Future<Output = Result<(), AppError>> + 'static, cx: &mut Context<Self>) {
        crate::lock::report(self, |s| &mut s.error, |_| true, task, cx)
    }
}
impl Render for WelcomeView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let heading = |key: &str, note: Option<&str>| {
            div()
                .flex()
                .gap(px(m.spacing[1]))
                .items_center()
                .child(div().font_weight(SEMIBOLD).child(t(key)))
                .when_some(note, |e, n| {
                    e.child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(t(n)))
                })
        };
        let core = s.core().clone();
        let language = LanguagePicker::render(
            s,
            false,
            cx.listener(|this, choice: &rokan_app::i18n::LanguageChoice, _, cx| {
                let choice = choice.clone();
                let settings = this.store.read(cx).core().settings();
                this.run(async move { settings.set_language(choice).await }, cx)
            }),
        );
        let cards = scale_cards(
            s.settings().ui_scale,
            theme,
            cx.listener(|this, scale: &u32, _, cx| {
                let scale = *scale;
                let settings = this.store.read(cx).core().settings();
                this.run(async move { settings.set_ui_scale(scale).await }, cx)
            }),
        );
        let rows = s
            .import()
            .sources
            .iter()
            .filter(|v| matches!(v.kind, SourceKind::SshConfig | SourceKind::FinalShell))
            .enumerate()
            .map(|(i, v)| {
                let kind = v.kind;
                let title = if kind == SourceKind::SshConfig {
                    t("ui-welcome-import-ssh")
                } else {
                    "FinalShell".into()
                };
                let count = if v.available {
                    v.count.map(|n| label_count("ui-welcome-configs".into(), n))
                } else {
                    Some(t("ui-welcome-import-none"))
                };
                div()
                    .flex()
                    .items_center()
                    .h(px(m.h40))
                    .pl(px(m.spacing[3]))
                    .pr(px(m.spacing[1] + m.spacing[0]))
                    .gap(px(m.spacing[1]))
                    .when(i > 0, |e| e.border_t(px(m.separator)).border_color(theme.color(Separator)))
                    .child(
                        div()
                            .text_color(theme.color(if v.available { TextEmphasis } else { TextTertiary }))
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.color(TextTertiary))
                            .font_family(theme.terminal_family.clone())
                            .children(v.path.clone().filter(|_| v.available)),
                    )
                    .children(count.map(|c| div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(c)))
                    .child(
                        button(t("ui-welcome-import-open"), ButtonKind::Secondary, ControlSize::Regular)
                            .id(("source", i))
                            .disabled(!v.available)
                            .on_click(move |_, w, cx| w.dispatch_action(Box::new(OpenImporter { kind: Some(kind) }), cx))
                            .build(theme),
                    )
            });
        div()
            .debug_selector(|| "welcome".into())
            .w(px(m.welcome_width))
            .flex()
            .flex_col()
            .gap(px(m.spacing[2]))
            .pb(px(m.spacing[5]))
            .child(
                div().flex().items_center().gap(px(m.spacing[3])).child(logo(m.h44)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(m.spacing[1]))
                        .child(
                            div()
                                .text_size(px(m.dialog_title))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.color(TextEmphasis))
                                .child(t("ui-welcome-title")),
                        )
                        .child(div().text_color(theme.color(TextSecondary)).child(t("ui-welcome-subtitle"))),
                ),
            )
            .child(heading("ui-language", None).mt(px(m.spacing[4] - m.spacing[2])))
            .child(div().flex().child(language))
            .child(heading("ui-welcome-scale", Some("ui-welcome-scale-hint")).mt(px(m.spacing[4] - m.spacing[2])))
            .child(cards)
            .child(heading("ui-import-title", Some("ui-welcome-import-hint")).mt(px(m.spacing[4] - m.spacing[2])))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .bg(theme.color(Panel))
                    .rounded(px(m.radius_panel))
                    .border(px(m.separator))
                    .border_color(theme.color(Separator))
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[2]))
                    .children(crate::backup::welcome_buttons(s, w, cx))
                    .child(div().flex_1())
                    .mt(px(m.spacing[4] - m.spacing[2]))
                    .pt(px(m.spacing[4]))
                    .border_t(px(m.separator))
                    .border_color(theme.color(Separator))
                    .children(
                        s.boot()
                            .failure
                            .as_ref()
                            .map(|e| e.message.clone())
                            .or_else(|| self.error.text().cloned())
                            .map(|e| error_text("welcome-error", e, theme)),
                    )
                    .child(
                        div().debug_selector(|| "welcome-continue".into()).child(
                            button(t("ui-welcome-start"), ButtonKind::Primary, ControlSize::Regular)
                                .id("welcome-continue")
                                .disabled(s.boot().pending.is_some())
                                .on_click(move |_, _, cx| {
                                    let core = core.clone();
                                    cx.spawn(async move |_| {
                                        let _ = core.finish_welcome().await;
                                    })
                                    .detach()
                                })
                                .build(theme),
                        ),
                    ),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::{open, shutdown};
    #[gpui_kit::test]
    fn choices_keep_a_newer_failure(cx: &mut gpui_kit::TestAppContext) {
        let (store, _, cx) = open(cx, rokan_app::backend::mock::MockScenario::FirstRun);
        let root = store.clone();
        let (view, cx) = cx.add_window_view(|_, cx| WelcomeView::new(root, cx));
        crate::lock::failure::tests::keeps_a_newer_failure(&view, |v| &v.error, |work, cx| view.update(cx, |v, cx| v.run(work, cx)), cx);
        shutdown(&store, cx)
    }
}
