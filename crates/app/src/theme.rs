//! UI and terminal themes. Format 1 identifies themes by file stem, with `name` as the title. One of a plugin is
//! `<plugin id>/<file stem>`, which no file of the user can be called.
//! Require JSON objects because serde can also accept positional arrays. Missing values
//! inherit defaults, but explicit nulls are invalid. Terminal ANSI palettes need 16 colors.
//! Keep opacity separate from RGB to preserve translucent builtin colors. User overrides
//! are opaque. The terminal font and one-pixel separator are independent of UI scale.
//! Motion durations are in seconds and distances are at unit scale.
//! A toast stays `toast_rest`, long enough for toast_rest / toast_character characters, plus toast_character for each one
//! more, up to toast_limit; `toast_seconds` works that out. `toast_linger` is what is left once the pointer leaves it.
//! A desktop scroll bar fades in over scrollbar_enter, stays scrollbar_rest after the last scroll and fades out over
//! scrollbar_exit, as AppKit's own overlay scroller does on the Mac. `edge_fade` is the height of the fade at the edge of
//! a sidebar, details or menu list with more content beyond it, the one gradient the design language allows.
//! Elevation shadows are cast in the terminal colour and edges in the separator's white; offsets and blurs are at unit
//! scale, and a layer or edge with zero opacity is not drawn. Both front ends read them, so their surfaces match.

use crate::layout::DOCK_SIZE;
use crate::plugins::official::Bundle;
use crate::plugins::text::line;
use crate::settings::FONT_SIZE;
use rokan_term::palette::Palette;
use rokan_term::vte::ansi::Rgb;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

const DARK: &str = include_str!("../themes/dark.json");

const COLORS: [&str; 42] = [
    "terminal",
    "background",
    "panel",
    "toolbar",
    "panel_raised",
    "field",
    "control",
    "hover_row",
    "hover_button",
    "selection_row",
    "selection_nav",
    "selection_segment",
    "text_selected",
    "hairline",
    "separator",
    "border",
    "track",
    "text_tertiary",
    "text_secondary",
    "text",
    "text_emphasis",
    "text_disabled",
    "icon",
    "button_primary",
    "status_ok",
    "status_warn",
    "status_alert",
    "status_info",
    "text_alert",
    "chart_blue",
    "chart_teal",
    "data",
    "distro_alpinelinux",
    "distro_archlinux",
    "distro_centos",
    "distro_debian",
    "distro_fedora",
    "distro_linuxmint",
    "distro_opensuse",
    "distro_redhat",
    "distro_rockylinux",
    "distro_ubuntu",
];

type Colors = [(Rgb, f32); COLORS.len()];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Density {
    Compact,
    Standard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FontRole {
    System,
    Family { name: String },
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ThemeSnapshot {
    pub colors: Vec<ThemeColor>,
    pub metrics: Metrics,
    pub fonts: Fonts,
    pub motion: MotionTokens,
    pub elevation: ElevationTokens,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MotionCurve {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MotionTokens {
    pub enter: MotionCurve,
    pub move_curve: MotionCurve,
    pub exit: MotionCurve,
    pub slide_response: f64,
    pub slide_damping_fraction: f64,
    pub slide_mass: f64,
    pub slide_stiffness: f64,
    pub slide_damping: f64,
    pub instant: f64,
    pub press: f64,
    pub release: f64,
    pub switch_slide: f64,
    pub appear_opacity: f64,
    pub appear_transform: f64,
    pub disappear: f64,
    pub page: f64,
    pub expand: f64,
    pub collapse: f64,
    pub drag_threshold: f64,
    pub row_action: f64,
    pub row: f64,
    pub row_delay: f64,
    pub row_delay_limit: u32,
    pub icon_action_limit: f64,
    pub icon_duration_limit: f64,
    pub chart_scale: f64,
    pub reduced_fade: f64,
    pub offset: f64,
    pub appear_scale: f64,
    pub press_scale: f64,
    pub icon_press_scale: f64,
    pub switch_stretch: f64,
    pub tooltip_delay: f64,
    pub tooltip_warmup: f64,
    pub tooltip_fade: f64,
    pub toast_rest: f64,
    pub toast_character: f64,
    pub toast_limit: f64,
    pub toast_linger: f64,
    pub scrollbar_enter: f64,
    pub scrollbar_rest: f64,
    pub scrollbar_exit: f64,
}

pub const MOTION: MotionTokens = MotionTokens {
    enter: MotionCurve {
        x1: 0.23,
        y1: 1.0,
        x2: 0.32,
        y2: 1.0,
    },
    move_curve: MotionCurve {
        x1: 0.77,
        y1: 0.0,
        x2: 0.175,
        y2: 1.0,
    },
    exit: MotionCurve {
        x1: 0.4,
        y1: 0.0,
        x2: 1.0,
        y2: 1.0,
    },
    slide_response: 0.32,
    slide_damping_fraction: 0.86,
    slide_mass: 1.0,
    slide_stiffness: 385.5,
    slide_damping: 33.8,
    instant: 0.12,
    press: 0.08,
    release: 0.16,
    switch_slide: 0.2,
    appear_opacity: 0.12,
    appear_transform: 0.2,
    disappear: 0.12,
    page: 0.2,
    expand: 0.24,
    collapse: 0.18,
    drag_threshold: 4.0,
    row_action: 0.1,
    row: 0.2,
    row_delay: 0.016,
    row_delay_limit: 8,
    icon_action_limit: 0.3,
    icon_duration_limit: 0.4,
    chart_scale: 0.3,
    reduced_fade: 0.1,
    offset: 4.0,
    appear_scale: 0.96,
    press_scale: 0.97,
    icon_press_scale: 0.92,
    switch_stretch: 3.0,
    tooltip_delay: 0.3,
    tooltip_warmup: 0.5,
    tooltip_fade: 0.09,
    toast_rest: 3.5,
    toast_character: 0.08,
    toast_limit: 15.0,
    toast_linger: 2.0,
    scrollbar_enter: 0.1,
    scrollbar_rest: 0.5,
    scrollbar_exit: 0.3,
};

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn toast_seconds(text: String) -> f64 {
    (text.chars().count() as f64 * MOTION.toast_character).clamp(MOTION.toast_rest, MOTION.toast_limit)
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ShadowLayer {
    pub y: f64,
    pub blur: f64,
    pub opacity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Elevation {
    pub contact: ShadowLayer,
    pub ambient: ShadowLayer,
    pub edge: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ElevationTokens {
    pub drag: Elevation,
    pub raised: Elevation,
    pub tooltip: Elevation,
    pub floating: Elevation,
    pub scrim: f64,
}

const NO_SHADOW: ShadowLayer = ShadowLayer {
    y: 0.0,
    blur: 0.0,
    opacity: 0.0,
};

pub const ELEVATION: ElevationTokens = ElevationTokens {
    drag: Elevation {
        contact: ShadowLayer {
            y: 1.0,
            blur: 2.0,
            opacity: 0.2,
        },
        ambient: ShadowLayer {
            y: 6.0,
            blur: 18.0,
            opacity: 0.4,
        },
        edge: 0.1,
    },
    raised: Elevation {
        contact: ShadowLayer {
            y: 1.0,
            blur: 2.0,
            opacity: 0.2,
        },
        ambient: NO_SHADOW,
        edge: 0.09,
    },
    tooltip: Elevation {
        contact: ShadowLayer {
            y: 2.0,
            blur: 8.0,
            opacity: 0.32,
        },
        ambient: NO_SHADOW,
        edge: 0.1,
    },
    floating: Elevation {
        contact: ShadowLayer {
            y: 8.0,
            blur: 24.0,
            opacity: 0.24,
        },
        ambient: ShadowLayer {
            y: 24.0,
            blur: 64.0,
            opacity: 0.42,
        },
        edge: 0.1,
    },
    scrim: 0.42,
};

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ThemeColor {
    pub name: String,
    pub hex: String,
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Metrics {
    pub scale: f32,
    pub dialog_title: f32,
    pub search_input: f32,
    pub title: f32,
    pub search_result: f32,
    pub body: f32,
    pub caption: f32,
    pub count: f32,
    pub group_offset: f32,
    pub group_tracking: f32,
    pub h20: f32,
    pub h24: f32,
    pub h28: f32,
    pub h32: f32,
    pub h36: f32,
    pub h40: f32,
    pub h44: f32,
    pub h48: f32,
    pub h56: f32,
    pub spacing: Vec<f32>,
    pub radius_bar: f32,
    pub radius_mark: f32,
    pub radius: f32,
    pub radius_panel: f32,
    pub radius_dialog: f32,
    pub icon_small: f32,
    pub icon: f32,
    pub separator: f32,
    pub min_window_width: f32,
    pub min_window_height: f32,
    pub sidebar_width: f32,
    pub sheet_width: f32,
    pub detail_width: f32,
    pub detail_min: f32,
    pub detail_max: f32,
    pub bottom_height: f32,
    pub dock_min: f32,
    pub dock_max: f32,
    pub center_min_width: f32,
    pub center_min_height: f32,
    pub search_max_width: f32,
    pub accent_line: f32,
    pub edge_fade: f32,
    pub split_menu_width: f32,
    pub split_tile_width: f32,
    pub editor_simple_width: f32,
    pub editor_advanced_width: f32,
    pub editor_advanced_height: f32,
    pub editor_nav_width: f32,
    pub editor_footer_height: f32,
    pub welcome_width: f32,
    pub scale_card_height: f32,
    pub chart_height: f32,
    pub scale_slider_width: f32,
    pub import_width: f32,
    pub progress_width: f32,
    pub progress_height: f32,
    pub time_column_width: f32,
    pub disabled_opacity: f32,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Fonts {
    pub ui: FontRole,
    pub terminal_family: String,
    pub terminal_size: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct Theme {
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) valid: bool,
    pub(crate) colors: Colors,
    pub(crate) palette: Palette,
    pub(crate) density: Option<Density>,
    pub(crate) terminal_font: Option<String>,
    pub(crate) terminal_font_size: Option<u32>,
}

#[derive(Deserialize)]
struct ThemeDoc {
    format: u32,
    #[serde(rename = "name")]
    _name: String,
    #[serde(default)]
    colors: BTreeMap<String, Hex>,
    #[serde(default, deserialize_with = "present")]
    density: Option<Density>,
    #[serde(default, deserialize_with = "present")]
    terminal_font: Option<String>,
    #[serde(default, deserialize_with = "present")]
    terminal_font_size: Option<u32>,
    #[serde(default, deserialize_with = "object")]
    terminal: TerminalDoc,
}

#[derive(Default, Deserialize)]
struct TerminalDoc {
    #[serde(default, deserialize_with = "present")]
    foreground: Option<Hex>,
    #[serde(default, deserialize_with = "present")]
    background: Option<Hex>,
    #[serde(default, deserialize_with = "present")]
    cursor: Option<Hex>,
    #[serde(default, deserialize_with = "present")]
    ansi: Option<[Hex; 16]>,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

fn object<'de, D: Deserializer<'de>, T: DeserializeOwned>(deserializer: D) -> Result<T, D::Error> {
    from_object(Map::deserialize(deserializer)?).map_err(D::Error::custom)
}

fn from_object<T: DeserializeOwned>(map: Map<String, Value>) -> serde_json::Result<T> {
    T::deserialize(Value::Object(map))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "String")]
struct Hex(Rgb);

impl TryFrom<String> for Hex {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Hex, &'static str> {
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()));
        let value = digits.and_then(|d| u32::from_str_radix(d, 16).ok()).ok_or("not #RRGGBB")?;
        let [_, r, g, b] = value.to_be_bytes();
        Ok(Hex(Rgb { r, g, b }))
    }
}

impl Theme {
    pub(crate) fn builtin() -> Theme {
        let mut theme = Theme::parse("dark", DARK.as_bytes(), &[(Rgb::default(), 1.0); COLORS.len()]);
        for ((_, alpha), name) in theme.colors.iter_mut().zip(COLORS) {
            *alpha = match name {
                "hairline" => 0.05,
                "separator" => 0.10,
                "border" => 0.13,
                "track" => 0.14,
                _ => 1.0,
            };
        }
        theme
    }

    pub(crate) fn parse(name: &str, bytes: &[u8], base: &Colors) -> Theme {
        let doc = serde_json::from_slice::<Map<String, Value>>(bytes).ok();
        let title = doc
            .as_ref()
            .and_then(|doc| doc.get("name")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| name.to_owned());
        let mut theme = Theme {
            name: name.to_owned(),
            title,
            valid: false,
            colors: *base,
            palette: Palette::default(),
            density: None,
            terminal_font: None,
            terminal_font_size: None,
        };
        let doc = doc
            .and_then(|doc| from_object::<ThemeDoc>(doc).ok())
            .filter(|doc| doc.format == 1 && doc.terminal_font_size.is_none_or(|size| FONT_SIZE.contains(&size)));
        if let Some(doc) = doc {
            for (color, name) in theme.colors.iter_mut().zip(COLORS) {
                *color = doc.colors.get(name).map_or(*color, |hex| (hex.0, 1.0));
            }
            let palette = &mut theme.palette;
            let terminal = doc.terminal;
            palette.foreground = terminal.foreground.map_or(palette.foreground, |hex| hex.0);
            palette.background = terminal.background.map_or(palette.background, |hex| hex.0);
            palette.cursor = terminal.cursor.map_or(palette.cursor, |hex| hex.0);
            palette.ansi = terminal.ansi.map_or(palette.ansi, |ansi| ansi.map(|hex| hex.0));
            theme.valid = true;
            theme.density = doc.density;
            theme.terminal_font = doc.terminal_font;
            theme.terminal_font_size = doc.terminal_font_size;
        }
        theme
    }

    pub(crate) fn of_plugin(b: &Bundle, base: &Colors) -> Vec<Theme> {
        let theme = |path: &String| {
            let file = b.package.files.iter().find(|f| f.path == *path)?;
            let mut theme = Theme::parse(&format!("{}/{}", b.package.manifest.id, path.strip_suffix(".json")?), &file.data, base);
            theme.title = line(&theme.title);
            Some(theme)
        };
        b.package.manifest.themes.iter().filter_map(theme).collect()
    }

    pub(crate) fn preview(b: &Bundle) -> Vec<Theme> {
        if b.package.manifest.themes.is_empty() {
            return vec![];
        }
        Theme::of_plugin(b, &Theme::builtin().colors)
    }

    pub(crate) fn color_list(&self) -> Vec<ThemeColor> {
        COLORS
            .iter()
            .zip(self.colors)
            .map(|(name, (color, alpha))| ThemeColor {
                name: (*name).to_owned(),
                hex: hex(color),
                alpha,
            })
            .collect()
    }
}

pub(crate) fn hex(Rgb { r, g, b }: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(crate) fn metrics(density: Density, ui_scale: u32) -> Metrics {
    let scale = ui_scale as f32 / 100.0;
    let extra = match density {
        Density::Compact => 0.0,
        Density::Standard => 4.0,
    };
    let height = |points: f32| (points + extra) * scale;
    Metrics {
        scale,
        dialog_title: 18.0 * scale,
        search_input: 18.0 * scale,
        title: 15.0 * scale,
        search_result: 14.0 * scale,
        body: 13.0 * scale,
        caption: 12.0 * scale,
        count: 11.0 * scale,
        group_offset: 4.0 * scale,
        group_tracking: 0.4 * scale,
        h20: height(20.0),
        h24: height(24.0),
        h28: height(28.0),
        h32: height(32.0),
        h36: height(36.0),
        h40: height(40.0),
        h44: height(44.0),
        h48: height(48.0),
        h56: height(56.0),
        spacing: [4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0].map(|space| space * scale).into(),
        radius_bar: 2.0 * scale,
        radius_mark: 4.0 * scale,
        radius: 6.0 * scale,
        radius_panel: 8.0 * scale,
        radius_dialog: 12.0 * scale,
        icon_small: 14.0 * scale,
        icon: 16.0 * scale,
        separator: 1.0,
        min_window_width: 960.0 * scale,
        min_window_height: 600.0 * scale,
        sidebar_width: 224.0 * scale,
        sheet_width: 640.0 * scale,
        detail_width: 320.0 * scale,
        detail_min: 288.0 * scale,
        detail_max: 480.0 * scale,
        bottom_height: 228.0 * scale,
        dock_min: *DOCK_SIZE.start() as f32 * scale,
        dock_max: *DOCK_SIZE.end() as f32 * scale,
        center_min_width: 896.0 * scale,
        center_min_height: 200.0 * scale,
        search_max_width: 360.0 * scale,
        accent_line: 2.0 * scale,
        edge_fade: 24.0 * scale,
        split_menu_width: 224.0 * scale,
        split_tile_width: 28.0 * scale,
        editor_simple_width: 560.0 * scale,
        editor_advanced_width: 860.0 * scale,
        editor_advanced_height: 566.0 * scale,
        editor_nav_width: 150.0 * scale,
        editor_footer_height: 64.0 * scale,
        welcome_width: 600.0 * scale,
        scale_card_height: height(78.0),
        chart_height: 96.0 * scale,
        scale_slider_width: 300.0 * scale,
        import_width: 920.0 * scale,
        progress_width: 32.0 * scale,
        progress_height: 4.0 * scale,
        time_column_width: 74.0 * scale,
        disabled_opacity: 0.4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppError;
    use crate::backend::ThemeFile;
    use crate::backend::mock::{MockBackend, MockScenario};
    use crate::i18n::Text;
    use crate::settings::ThemeOption;
    use crate::testing::start;

    fn file(name: &str, json: &str) -> ThemeFile {
        ThemeFile {
            name: name.into(),
            bytes: Some(json.as_bytes().to_vec()),
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4 * b.abs().max(1.0)
    }

    #[tokio::test]
    async fn builtin_and_user_themes() {
        let dark = Theme::builtin();
        assert!(dark.valid);
        assert_eq!((dark.name.as_str(), dark.title.as_str()), ("dark", "Dark"));
        let colors = dark.color_list();
        let text = Theme::parse("t", br##"{"format":1,"name":"T","colors":{"text":"#0a0B0c"}}"##, &dark.colors);
        assert!(text.valid);
        for (i, color) in colors.iter().enumerate() {
            let name = &color.name;
            let expected = if name == "text" { (Rgb { r: 10, g: 11, b: 12 }, 1.0) } else { dark.colors[i] };
            assert_eq!(text.colors[i], expected, "{name}");
        }
        let border = Theme::parse("b", br##"{"format":1,"name":"B","colors":{"border":"#FFFFFF"}}"##, &dark.colors);
        assert_eq!(border.color_list().iter().find(|c| c.name == "border").unwrap().alpha, 1.0);
        let ansi = |n: usize| format!(r#"{{"format":1,"name":"A","terminal":{{"ansi":[{}]}}}}"#, vec![r##""#000000""##; n].join(","));
        assert!(Theme::parse("a", ansi(16).as_bytes(), &dark.colors).valid);
        for bad in [
            r##"{"format":1,"name":"Bad","colors":{"text":"#GGG"}}"##.to_owned(),
            r##"{"format":1,"name":"Bad","colors":{"text":"#GGGGGG"}}"##.to_owned(),
            r##"{"format":1,"name":"Bad","colors":{"text":"#+12345"}}"##.to_owned(),
            r#"{"format":1,"name":"Bad","terminal":{"cursor":"red"}}"#.to_owned(),
            r#"{"format":1,"name":"Bad","terminal_font_size":40}"#.to_owned(),
            r#"{"format":2,"name":"Bad"}"#.to_owned(),
            r#"{"format":1}"#.to_owned(),
            r#"{"format":1,"name":7}"#.to_owned(),
            r#"{"format":1,"name":"N","terminal":{"foreground":null}}"#.to_owned(),
            r#"{"format":1,"name":"N","terminal":{"ansi":null}}"#.to_owned(),
            r#"{"format":1,"name":"N","terminal":null}"#.to_owned(),
            r#"{"format":1,"name":"N","density":null}"#.to_owned(),
            r#"{"format":1,"name":"N","colors":{"text":null}}"#.to_owned(),
            r#"[1,"Title"]"#.to_owned(),
            r#"{"format":1,"name":"N","terminal":[]}"#.to_owned(),
            "not json".to_owned(),
            ansi(15),
        ] {
            let theme = Theme::parse("bad", bad.as_bytes(), &dark.colors);
            assert!(!theme.valid, "{bad}");
            assert_eq!(theme.colors, dark.colors);
        }

        let mock = MockBackend::new(MockScenario::FirstRun);
        mock.set_user_themes(vec![
            file("bad", r##"{"format":1,"name":"Bad","colors":{"text":"#GGG"}}"##),
            file("dark", r#"{"format":1,"name":"Shadow"}"#),
            file("fg", r##"{"format":1,"name":"Fg","terminal":{"foreground":"#102030"}}"##),
            ThemeFile {
                name: "locked".into(),
                bytes: None,
            },
        ]);
        let (app, _rec) = start(mock, "en-US").await;
        let settings = app.settings();
        let option = |name: &str, title: &str, valid| ThemeOption {
            name: name.into(),
            title: title.into(),
            valid,
            group: None,
        };
        assert_eq!(
            settings.state().themes,
            [
                option("dark", "Dark", true),
                option("bad", "Bad", false),
                option("fg", "Fg", true),
                option("locked", "locked", false)
            ]
        );
        let error = |id| {
            Err(AppError::Failed {
                message: Text::new(id).render("en"),
            })
        };
        assert_eq!(settings.set_theme("bad".into()).await, error("settings-theme-invalid"));
        assert_eq!(settings.set_theme("missing".into()).await, error("settings-theme-not-found"));
        assert_eq!(settings.state().theme, "dark");
        settings.set_theme("fg".into()).await.unwrap();
        let expected = Palette {
            foreground: Rgb { r: 0x10, g: 0x20, b: 0x30 },
            ..Palette::default()
        };
        assert_eq!(settings.palette(), expected);
        assert_eq!(settings.theme().colors, dark.color_list());
    }

    #[tokio::test]
    async fn motion_tokens_match_the_shared_spec() {
        let (app, _rec) = start(MockBackend::new(MockScenario::FirstRun), "en-US").await;
        let m = app.settings().theme().motion;
        let points = |c: MotionCurve| [c.x1, c.y1, c.x2, c.y2];
        assert_eq!(points(m.enter), [0.23, 1.0, 0.32, 1.0]);
        assert_eq!(points(m.move_curve), [0.77, 0.0, 0.175, 1.0]);
        assert_eq!(points(m.exit), [0.4, 0.0, 1.0, 1.0]);
        assert_eq!([m.slide_response, m.slide_damping_fraction], [0.32, 0.86]);
        assert_eq!([m.slide_mass, m.slide_stiffness, m.slide_damping], [1.0, 385.5, 33.8]);
        assert_eq!([m.instant, m.press, m.release, m.switch_slide], [0.12, 0.08, 0.16, 0.2]);
        assert_eq!([m.appear_opacity, m.appear_transform, m.disappear, m.page], [0.12, 0.2, 0.12, 0.2]);
        assert_eq!([m.expand, m.collapse, m.row, m.row_delay], [0.24, 0.18, 0.2, 0.016]);
        assert_eq!(m.row_delay_limit, 8);
        assert_eq!(
            [m.icon_action_limit, m.icon_duration_limit, m.chart_scale, m.reduced_fade],
            [0.3, 0.4, 0.3, 0.1]
        );
        assert_eq!(
            [m.offset, m.appear_scale, m.press_scale, m.icon_press_scale, m.switch_stretch],
            [4.0, 0.96, 0.97, 0.92, 3.0]
        );
        assert_eq!(m.drag_threshold, 4.0);
        assert_eq!(m.row_action, 0.1);
        assert_eq!([m.tooltip_delay, m.tooltip_warmup, m.tooltip_fade], [0.3, 0.5, 0.09]);
        assert_eq!([m.toast_rest, m.toast_character, m.toast_limit, m.toast_linger], [3.5, 0.08, 15.0, 2.0]);
        assert_eq!([m.scrollbar_enter, m.scrollbar_rest, m.scrollbar_exit], [0.1, 0.5, 0.3]);
    }

    #[test]
    fn a_toast_stays_longer_for_longer_text_up_to_the_limit() {
        for (characters, seconds) in [(0, 3.5), (3, 3.5), (43, 3.5), (50, 4.0), (100, 8.0), (400, 15.0)] {
            assert!((toast_seconds("字".repeat(characters)) - seconds).abs() < 1e-9, "{characters}");
        }
    }

    #[tokio::test]
    async fn elevation_tokens_match_the_shared_spec() {
        let (app, _rec) = start(MockBackend::new(MockScenario::FirstRun), "en-US").await;
        let e = app.settings().theme().elevation;
        let layers = |e: Elevation| [e.contact, e.ambient].map(|l| [l.y, l.blur, l.opacity]);
        assert_eq!(layers(e.drag), [[1.0, 2.0, 0.2], [6.0, 18.0, 0.4]]);
        assert_eq!(e.drag.edge, 0.1);
        assert_eq!(layers(e.raised), [[1.0, 2.0, 0.2], [0.0; 3]]);
        assert_eq!(layers(e.tooltip), [[2.0, 8.0, 0.32], [0.0; 3]]);
        assert_eq!(layers(e.floating), [[8.0, 24.0, 0.24], [24.0, 64.0, 0.42]]);
        assert_eq!([e.raised.edge, e.tooltip.edge, e.floating.edge, e.scrim], [0.09, 0.1, 0.1, 0.42]);
    }

    #[test]
    fn metrics_scale_with_ui_zoom() {
        for (density, zoom) in [(Density::Compact, 80), (Density::Standard, 120)] {
            let base = metrics(density, 100);
            let scaled = metrics(density, zoom);
            let factor = zoom as f32 / 100.0;
            assert!(close(scaled.h24, base.h24 * factor) && close(scaled.body, base.body * factor), "{zoom}");
            assert!(close(scaled.min_window_width, base.min_window_width * factor), "{zoom}");
            assert_eq!(scaled.separator, base.separator, "{zoom}");
        }
    }
}
