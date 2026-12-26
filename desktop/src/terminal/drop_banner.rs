//! Mirrors DropBanner.swift. Keep pending paths until insertion is accepted.
use super::view::TerminalView;
use crate::{theme::ThemeColorName::*, ui};
use gpui_kit::{Context, Div, div, prelude::*, px};
use rokan_app::i18n::t;
impl TerminalView {
    pub(super) fn drop_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let d = self.drops.read(cx);
        let text = if let Some(e) = &d.error {
            e.clone()
        } else if d.sending > 0 {
            t("ui-terminal-uploading")
        } else if !d.pending.is_empty() {
            t("ui-terminal-uploaded")
        } else {
            return None;
        };
        let mut bar = div()
            .debug_selector(|| "drop-banner".into())
            .flex()
            .items_center()
            .px(px(m.spacing[1]))
            .h(px(m.h32))
            .bg(theme.color(Panel))
            .text_size(px(m.caption))
            .text_color(theme.color(if d.error.is_some() { TextAlert } else { TextSecondary }))
            .child(div().flex_1().truncate().child(text));
        if !d.pending.is_empty() {
            bar = bar.child(
                ui::button(t("ui-terminal-insert-path"), ui::ButtonKind::Primary, ui::ControlSize::Compact)
                    .id("insert-drop")
                    .on_click(cx.listener(|s, _, w, cx| {
                        if s.available().is_some_and(|t| t.insert(&s.drops.read(cx).pending.concat())) {
                            s.drops.update(cx, |d, _| d.pending.clear());
                            s.activate(w, cx);
                            cx.notify()
                        }
                    }))
                    .build(theme),
            )
        }
        if d.error.is_some() || !d.pending.is_empty() {
            bar = bar.child(
                ui::button(t("ui-close"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.drops.update(cx, |d, _| {
                            d.error = None;
                            d.pending.clear();
                        });
                        cx.notify()
                    }))
                    .build(theme),
            )
        }
        Some(bar)
    }
}
