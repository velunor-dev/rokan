//! Mirrors RokanViews/Overview/HostCells.swift UsageCell and Processes/ProcessTable.swift.
use crate::theme::{
    Theme,
    ThemeColorName::{self, *},
};
use gpui_kit::{Div, div, prelude::*, px, relative};
use rokan_app::monitor::MonitorLevel;

fn color(level: MonitorLevel, stale: bool) -> ThemeColorName {
    if stale {
        return TextTertiary;
    }
    match level {
        MonitorLevel::Normal => Data,
        MonitorLevel::High => StatusWarn,
        MonitorLevel::Alert => StatusAlert,
    }
}

pub fn bar(fraction: f64, level: MonitorLevel, stale: bool, t: &Theme) -> Div {
    colored_bar(fraction, color(level, stale), t)
}

pub(crate) fn colored_bar(fraction: f64, ink: ThemeColorName, t: &Theme) -> Div {
    div()
        .w_full()
        .h(px(t.metrics.progress_height))
        .rounded_full()
        .bg(t.color(Track))
        .child(div().h_full().rounded_full().w(relative(fraction.clamp(0., 1.) as f32)).bg(t.color(ink)))
}

#[test]
fn meter_levels() {
    use MonitorLevel::*;
    for (level, expected) in [(Normal, Data), (High, StatusWarn), (Alert, StatusAlert)] {
        assert_eq!(color(level, false), expected);
        assert_eq!(color(level, true), TextTertiary);
    }
}
