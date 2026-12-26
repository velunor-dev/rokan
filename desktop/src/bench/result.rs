//! Mirrors RokanViews/Bench/BenchResult.swift. Only compare matching host and score versions.
use super::*;
use rokan_app::format::{DateStyle, display_date};
pub fn time(at: i64) -> String {
    display_date(at, DateStyle::Collected, None)
}
pub fn value(line: &BenchLine) -> String {
    line.skipped_text.as_ref().unwrap_or(&line.value_text).clone()
}
pub fn row(title: String, values: impl IntoIterator<Item = String>, header: bool, changes: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .flex()
        .items_center()
        .gap(px(m.spacing[1]))
        .px(px(m.spacing[1]))
        .min_h(px(m.h32))
        .border_b(px(m.separator))
        .border_color(theme.color(Hairline))
        .text_size(px(if header { m.caption } else { m.body }))
        .text_color(theme.color(if header { TextTertiary } else { Text }))
        .child(div().w(px(m.spacing[4] * 7.)).child(title))
        .children(values.into_iter().enumerate().map(|(i, text)| {
            let ink = if header || changes && i == 1 {
                TextSecondary
            } else if changes && i == 2 {
                if text.starts_with('-') { StatusWarn } else { StatusOk }
            } else {
                Text
            };
            div()
                .min_w_0()
                .flex_1()
                .text_right()
                .when(!header, |e| e.font_family(theme.terminal_family.clone()))
                .text_color(theme.color(ink))
                .child(text)
        }))
}
fn date(at: i64) -> String {
    display_date(at, DateStyle::Calendar, None)
}
pub fn previous_title(old: Option<&BenchRecord>) -> String {
    old.map_or_else(|| t("ui-bench-previous"), |r| format!("{} {}", t("ui-bench-previous"), date(r.at)))
}
pub fn body(record: &BenchRecord, history: &[BenchRecord], theme: &Theme) -> Div {
    let old = history
        .iter()
        .find(|r| Some(r.id) == record.previous && r.connection == record.connection && r.version == record.version);
    let version = label("ui-bench-version", "version", record.version);
    let m = &theme.metrics;
    let mut body = div()
        .child(
            div()
                .text_color(theme.color(TextSecondary))
                .text_size(px(m.caption))
                .pb(px(m.spacing[2]))
                .child(
                    [record.configuration.as_str(), &version]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                ),
        )
        .child(row(
            t("ui-bench-item"),
            [t("ui-bench-current"), previous_title(old), t("ui-bench-change")],
            true,
            false,
            theme,
        ));
    for l in &record.lines {
        let prev = old.and_then(|r| r.lines.iter().find(|p| p.item == l.item));
        let before = prev.map(value).unwrap_or_else(|| {
            if old.is_some() && matches!(l.item, BenchStage::NetDown | BenchStage::NetUp) {
                "—".into()
            } else {
                String::new()
            }
        });
        body = body.child(row(
            l.label.clone(),
            [value(l), before, prev.and(l.delta_text.clone()).unwrap_or_default()],
            false,
            true,
            theme,
        ));
        if l.item == BenchStage::CpuMulti
            && let Some(ratio) = &record.multiplier
        {
            body = body.child(ui::tooltip(
                "bench-ratio",
                t("ui-tip-bench-ratio"),
                row(
                    t("ui-bench-ratio"),
                    [ratio.clone(), old.and_then(|r| r.multiplier.clone()).unwrap_or_default(), String::new()],
                    false,
                    true,
                    theme,
                ),
                theme,
            ))
        }
    }
    if !record.latency.is_empty() {
        body = body.child(
            div()
                .py(px(m.spacing[2]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(t("ui-bench-latency")),
        );
        for pair in record.latency.chunks(2) {
            body = body.child(div().flex().gap(px(m.spacing[6])).children(pair.iter().map(|r| {
                div()
                    .flex_1()
                    .id(r.region_text.clone())
                    .border_b(px(m.separator))
                    .border_color(theme.color(Hairline))
                    .child(ui::key_value_line("bench-latency", r.region_text.clone(), r.ms_text.clone(), true, theme))
            })))
        }
    }
    if let Some(r) = history.iter().find(|r| r.version != record.version) {
        body = body.child(
            div()
                .pt(px(m.spacing[2]))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(label("ui-bench-excluded", "date", date(r.at))),
        )
    }
    body
}
