//! Mirrors RokanViews/Dock/DockModel.swift. Give way without changing persisted sizes.
use rokan_app::{
    layout::{
        Dock::{self, *},
        DockState, PageLayout,
    },
    theme::Metrics,
};
pub const DOCKS: [Dock; 3] = [Leading, Bottom, Trailing];
pub fn state(layout: &PageLayout, d: Dock) -> &DockState {
    match d {
        Leading => &layout.leading,
        Bottom => &layout.bottom,
        Trailing => &layout.trailing,
    }
}
pub fn standard(m: &Metrics, d: Dock) -> f32 {
    match d {
        Leading => m.sidebar_width,
        Bottom => m.bottom_height,
        Trailing => m.detail_width,
    }
}
fn snap(m: &Metrics, size: f32) -> f32 {
    let grid = m.spacing[6];
    ((size / grid).round() * grid).clamp(m.detail_min, m.detail_max)
}
pub fn stored(m: &Metrics, d: Dock, points: f32) -> u32 {
    let size = if d == Trailing { snap(m, points) } else { points };
    ((size / m.scale + 0.01) as u32).clamp(*rokan_app::layout::DOCK_SIZE.start(), *rokan_app::layout::DOCK_SIZE.end())
}
#[derive(Clone, Copy)]
pub struct Fit {
    pub width: f32,
    pub height: f32,
    pub sizes: [f32; 3],
    pub maximized: bool,
}
impl Fit {
    pub fn new(m: &Metrics, layout: &PageLayout, area: (f32, f32), auto: bool, shown: [bool; 3], maximized: bool, preview: Option<(Dock, f32)>) -> Self {
        let (width, height) = area;
        let across = width - m.center_min_width;
        let down = height - m.center_min_height - m.separator;
        let mut sizes = DOCKS.map(|d| {
            let st = state(layout, d);
            if st.collapsed || st.panels.is_empty() {
                return 0.;
            }
            let default = standard(m, d);
            let size = st.size.map_or(default, |p| p as f32 * m.scale);
            if let Some((_, size)) = preview.filter(|(dock, _)| *dock == d) {
                return size;
            }
            match d {
                Trailing => snap(m, size).min(if shown[2] {
                    m.detail_max
                } else {
                    default.max((across / m.spacing[6]).floor() * m.spacing[6])
                }),
                Leading => size.min(across.max(default)),
                Bottom => size.min(down.max(default)),
            }
        });
        if auto {
            if !shown[2] && !matches!(preview, Some((Trailing, _))) && sizes[2] + sizes[0] > across {
                sizes[2] = 0.;
            }
            if !maximized && !shown[1] && sizes[1] > down {
                sizes[1] = 0.;
            }
            if !shown[0] && sizes[0] + sizes[2] > across {
                sizes[0] = 0.;
            }
        }
        Self {
            width,
            height,
            maximized: maximized && sizes[1] > 0.,
            sizes,
        }
    }
    pub fn size(self, d: Dock) -> f32 {
        self.sizes[d as usize]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::quiet;
    #[test]
    fn docks_give_way_at_min_width() {
        let core = quiet(rokan_app::backend::mock::MockScenario::FirstRun);
        let m = core.settings().theme().metrics;
        let mut l = PageLayout::default();
        for s in [&mut l.leading, &mut l.bottom, &mut l.trailing] {
            s.panels.push("test".into());
        }
        for (w, h, expected) in [
            (1440., 900., [true, true, true]),
            (1200., 900., [true, true, false]),
            (1200., 400., [true, false, false]),
            (960., 400., [false, false, false]),
        ] {
            let fit = Fit::new(&m, &l, (w, h), true, [false; 3], false, None);
            assert_eq!(fit.sizes.map(|v| v > 0.), expected);
            assert!(w - fit.size(Leading) - fit.size(Trailing) >= 896.);
        }
        core.shutdown();
    }
}
