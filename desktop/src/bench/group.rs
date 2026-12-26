//! Mirrors RokanViews/Bench/BenchGroup.swift.
use super::*;
pub(super) fn unavailable(id: &str, status: BenchAvailability, s: &Store, cx: &App) -> Div {
    use BenchAvailability::*;
    if matches!(status, NeedsAgent | NeedsUpdate)
        && let Some(mut a) = s.core().monitor().agent(id.into())
    {
        if a.state == rokan_app::monitor::MonitorAgentState::Absent {
            a.text = t("ui-bench-install")
        }
        return monitor::install_controls(id, &a, s, cx);
    }
    div().text_color(s.theme().color(TextSecondary)).child(t(match status {
        Unsupported => "ui-bench-unsupported",
        NeedsAgent | NeedsUpdate => "ui-bench-install",
        _ => "ui-bench-offline",
    }))
}
fn summary(r: &BenchRecord) -> String {
    let scores = r
        .lines
        .iter()
        .filter_map(|line| {
            Some(label(
                match line.item {
                    BenchStage::Cpu => "ui-bench-single",
                    BenchStage::CpuMulti => "ui-bench-multi",
                    _ => return None,
                },
                "score",
                &line.value_text,
            ))
        })
        .collect::<Vec<_>>();
    if scores.is_empty() {
        return r.lines.first().map(|l| format!("{} {}", l.label, result::value(l))).unwrap_or_default();
    }
    scores.join(" · ")
}
pub(crate) fn body(id: &str, history: &[BenchRecord], root: &Entity<Store>, cx: &App) -> Div {
    let s = root.read(cx);
    let theme = s.theme();
    let m = &theme.metrics;
    let bench = s.features.bench.read(cx);
    let preview = bench.preview;
    let state = bench.entry(id).map(|e| &e.state);
    let action = |page| {
        let root = root.clone();
        let id = id.to_owned();
        move |_: &gpui_kit::ClickEvent, w: &mut Window, cx: &mut App| flow::present(root.clone(), id.clone(), page, preview, w, cx)
    };
    let mut group = div().text_size(px(m.caption)).border_b(px(m.separator)).border_color(theme.color(Hairline));
    for (i, r) in history.iter().enumerate() {
        let time = result::time(r.at);
        let summary = summary(r);
        let delta = if r.current_version {
            r.lines.first().and_then(|l| l.delta_text.clone()).unwrap_or_default()
        } else {
            t("ui-bench-old")
        };
        let ink = if !r.current_version {
            TextTertiary
        } else if delta.starts_with('-') {
            StatusWarn
        } else {
            StatusOk
        };
        group = group.child(
            ui::control(("bench-history", i), format!("{time} {summary} {delta}"), theme)
                .w_full()
                .h(px(m.h32))
                .gap(px(m.spacing[1]))
                .px(px(m.spacing[2]))
                .when(i == 0, |e| e.bg(theme.color(HoverRow)))
                .child(div().text_color(theme.color(TextTertiary)).child(time))
                .child(div().flex_1().truncate().child(summary))
                .child(div().text_color(theme.color(ink)).child(delta))
                .on_click(action(Page::Result(r.id))),
        )
    }
    let status = s.core().bench().availability(id.into());
    let buttons = div().flex().flex_wrap().gap(px(m.spacing[1])).p(px(m.spacing[2]));
    let buttons = if matches!(status, BenchAvailability::Ready | BenchAvailability::Running) {
        let (title, page) = if let Some(BenchState::Running { stage_text, .. }) = state {
            (format!("{} · {stage_text}", t("ui-bench-running")), Page::Progress)
        } else {
            (t("ui-bench-open"), Page::Confirm)
        };
        buttons
            .child(
                ui::button(title, ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .icon(Glyph::Lightning)
                    .id("bench-open")
                    .on_click(action(page))
                    .build(theme),
            )
            .child(
                ui::button(t("ui-bench-compare"), ui::ButtonKind::Text, ui::ControlSize::Regular)
                    .id("bench-compare")
                    .on_click(action(Page::Compare))
                    .build(theme),
            )
    } else {
        buttons.child(unavailable(id, status, s, cx))
    };
    group = group.child(buttons);
    if let Some(BenchState::Failed { text }) = state {
        group = group.child(ui::error_text(format!("bench-failure-{id}"), text.clone(), theme))
    }
    group
}
