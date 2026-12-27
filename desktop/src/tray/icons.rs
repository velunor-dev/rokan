//! Geometry and quantization follow TrayIconImage.swift and PinIcon.swift. A 3x5
//! bitmap alphabet fits even "100%" in a 16px cell without a system font lookup.
//! The Windows icon owns the last raster. Keep its key per slot, not an unbounded
//! collection of combinations of live values.
use rokan_app::pins::PinStyle;
#[cfg(any(not(target_os = "macos"), test))]
use rokan_app::tray::TrayIcon;
use std::fmt::Write as _;

pub(crate) const SIDE: f32 = 18.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Image {
    #[cfg(any(not(target_os = "macos"), test))]
    Main(TrayIcon),
    Pin {
        style: PinStyle,
        live: bool,
        values: [Option<(u16, bool)>; 3],
        alert_rgb: u32,
    },
}
#[cfg(any(windows, test))]
#[derive(Default)]
pub(crate) struct Cache(Option<(Image, u32, bool)>);

#[cfg(any(windows, test))]
impl Cache {
    pub fn update(&mut self, image: Image, size: u32, light: bool) -> Option<Vec<u8>> {
        let key = (image, size, light);
        if self.0 == Some(key) {
            return None;
        }
        self.0 = Some(key);
        Some(image.pixels(size, light))
    }
}

impl Image {
    pub fn pin(style: PinStyle, live: bool, samples: &[(Option<u16>, bool)]) -> Self {
        let mut values = [None; 3];
        for (slot, &(value, alert)) in values.iter_mut().zip(samples) {
            let n = match (style, value) {
                (_, None) => u16::MAX,
                (PinStyle::Bars, Some(n)) => (n * 28 + 500) / 1000,
                (PinStyle::Number, Some(n)) => rokan_app::format::rounded_percent(n),
                (_, Some(n)) => n / 10,
            };
            *slot = Some((n, alert));
            if style == PinStyle::Number {
                break;
            }
        }
        Self::Pin {
            style,
            live,
            values,
            alert_rgb: 0,
        }
    }
    pub fn themed(mut self, theme: &crate::theme::Theme) -> Self {
        match &mut self {
            Self::Pin { alert_rgb, values, .. } if values.iter().flatten().any(|(_, alert)| *alert) => {
                *alert_rgb = u32::from(theme.color(crate::theme::ThemeColorName::StatusAlert).to_rgb()) >> 8;
            }
            _ => {}
        }
        self
    }
    pub fn svg(self, light: bool, side: f32) -> String {
        let ink = if light { "black" } else { "white" };
        let mut svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}" viewBox="0 0 {SIDE} {SIDE}">"#);
        match self {
            #[cfg(any(not(target_os = "macos"), test))]
            Self::Main(state) => {
                let glyph = if state == TrayIcon::Locked {
                    "M6.25 7.5V6.5C6.25 4 9.75 4 9.75 6.5V7.5"
                } else {
                    "M4.5 6.5L6.5 8 4.5 9.5M8.5 10H11.5"
                };
                write!(svg,r#"<g transform="scale(1.125)" fill="{ink}"><g stroke="{ink}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"><rect x="1.5" y="2.5" width="13" height="11" rx="2.5"/><path d="{glyph}"/></g>"#).unwrap();
                svg.push_str(match state {
                    TrayIcon::Locked => r#"<rect x="4.75" y="7.5" width="6.5" height="4" rx="1"/>"#,
                    TrayIcon::Attention => r#"<circle cx="13.5" cy="2.5" r="2.5"/>"#,
                    TrayIcon::Normal => "",
                });
                svg.push_str("</g>");
            }
            Self::Pin {
                style,
                live,
                values,
                alert_rgb,
            } => {
                let alert_color = format!("#{alert_rgb:06x}");
                for (i, (n, alert)) in values.into_iter().flatten().enumerate() {
                    let color = if alert { &alert_color } else { ink };
                    let empty = n == u16::MAX;
                    match style {
                        PinStyle::Bars => {
                            let x = 1 + 6 * i;
                            if live {
                                write!(svg, r#"<rect x="{x}" y="2" width="4" height="14" rx="1" fill="{ink}" opacity=".25"/>"#).unwrap();
                                if !empty && n > 0 {
                                    let h = n as f32 / 2.;
                                    write!(svg, r#"<rect x="{x}" y="{}" width="4" height="{h}" rx="1" fill="{color}"/>"#, 16. - h).unwrap();
                                }
                            } else {
                                write!(svg, r#"<rect x="{x}.5" y="2.5" width="3" height="13" rx=".5" stroke="{ink}" fill="none"/>"#).unwrap();
                            }
                        }
                        PinStyle::Rings => {
                            let r = [7.6, 5., 2.4][i];
                            write!(
                                svg,
                                r#"<g fill="none" transform="rotate(-90 9 9)" stroke-width="{}"><circle cx="9" cy="9" r="{r}" stroke="{ink}" opacity="{}"/>"#,
                                if live { 1.8 } else { 1. },
                                if live { 0.25 } else { 1. }
                            )
                            .unwrap();
                            if !empty && n > 0 {
                                let arc = std::f32::consts::TAU * r * n as f32 / 100.;
                                write!(
                                    svg,
                                    r#"<circle cx="9" cy="9" r="{r}" stroke="{color}" stroke-dasharray="{arc} 100" stroke-linecap="round"/>"#
                                )
                                .unwrap();
                            }
                            svg.push_str("</g>");
                        }
                        PinStyle::Number => {
                            let text = if empty { "-".into() } else { format!("{n}%") };
                            let x = (16 - text.len() * 4) / 2;
                            write!(svg, r#"<g transform="scale(1.125) translate({x} 3) scale(1 2)" fill="{color}">"#).unwrap();
                            for (i, b) in text.bytes().enumerate() {
                                let bits = match b {
                                    b'%' => 0b101_001_010_100_101,
                                    b'-' => 0b000_000_111_000_000,
                                    _ => [0o75557, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757, 0o75717][(b - b'0') as usize],
                                };
                                for j in 0..15 {
                                    if bits & (1 << (14 - j)) != 0 {
                                        write!(svg, r#"<rect x="{}" y="{}" width="1" height="1"/>"#, 4 * i + j % 3, j / 3).unwrap();
                                    }
                                }
                            }
                            svg.push_str("</g>");
                        }
                    }
                }
            }
        }
        svg.push_str("</svg>");
        svg
    }

    #[cfg(any(not(target_os = "macos"), test))]
    pub fn pixels(self, size: u32, light: bool) -> Vec<u8> {
        let tree = resvg::usvg::Tree::from_str(&self.svg(light, size as f32), &Default::default()).unwrap();
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
        resvg::render(&tree, Default::default(), &mut pixmap.as_mut());
        pixmap.take()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_icon_pixels_cached_by_input() {
        let mut cache = Cache::default();
        for (state, size, light) in [
            (TrayIcon::Normal, 16, true),
            (TrayIcon::Attention, 16, true),
            (TrayIcon::Locked, 20, true),
            (TrayIcon::Locked, 20, false),
        ] {
            let key = Image::Main(state);
            let pixels = cache.update(key, size, light).unwrap();
            assert_eq!(pixels.len(), size as usize * size as usize * 4);
            assert!(pixels.as_chunks::<4>().0.iter().any(|px| px[3] > 128 && px[0] == if light { 0 } else { 255 }));
            assert!(cache.update(key, size, light).is_none());
        }
    }
    #[test]
    fn pin_icon_number_shows_first_metric() {
        let mut seen = std::collections::HashSet::new();
        for n in 0..=100 {
            let key = Image::pin(PinStyle::Number, true, &[(Some(n * 10), false), (Some(200), false)]);
            assert_eq!(key, Image::pin(PinStyle::Number, true, &[(Some(n * 10), false)]));
            let pixels = key.pixels(16, false);
            assert!(pixels.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).count() > 8);
            assert!(seen.insert(pixels));
        }
    }
    #[test]
    fn pin_icon_number_rounds_like_the_panel() {
        let number = |n| Image::pin(PinStyle::Number, true, &[(Some(n), false)]);
        assert_ne!(number(344), number(345));
        assert_eq!(number(345), number(354));
    }
    #[test]
    fn pin_icon_bars_and_rings_match_metric_count() {
        for style in [PinStyle::Bars, PinStyle::Rings] {
            let mut last = 0;
            for count in 1..=3 {
                let pixels = Image::pin(style, true, &[(Some(1000), false); 3][..count]).pixels(32, false);
                let area = pixels.as_chunks::<4>().0.iter().filter(|p| p[3] > 128).count();
                assert!(area > last);
                last = area;
            }
        }
    }
}
