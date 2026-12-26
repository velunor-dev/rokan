//! Mirrors RokanViews/Bench/BenchProgress.swift. Only the active stage has a partial value.
use super::*;
pub fn body(entry: &BenchEntry, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let phases = entry.phases.iter().map(|phase| {
        let ink = theme.color(if phase.active { ChartBlue } else { StatusOk });
        div()
            .flex()
            .items_center()
            .gap(px(m.spacing[2]))
            .min_h(px(m.h32))
            .child(
                div()
                    .w(px(7. * m.spacing[4]))
                    .when(!phase.active && phase.fraction < 1., |e| e.text_color(theme.color(TextTertiary)))
                    .child(phase.title.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .h(px(m.spacing[1]))
                    .rounded_full()
                    .bg(theme.color(Track))
                    .child(div().w(gpui_kit::relative(phase.fraction)).h_full().rounded_full().bg(ink)),
            )
            .child(
                div()
                    .w(px(m.h44 * 2.))
                    .text_right()
                    .text_color(theme.color(if phase.active { ChartBlue } else { TextSecondary }))
                    .child(phase.status.clone()),
            )
    });
    div().children(phases).child(
        div()
            .pt(px(m.spacing[2]))
            .text_size(px(m.caption))
            .text_color(theme.color(TextSecondary))
            .child(entry.remaining.clone()),
    )
}
