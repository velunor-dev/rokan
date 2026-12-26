//! Text fields use the native Mac selection blue independently of table row selection.
//! AppKit tertiaryLabelColor uses translucent white in Dark Aqua and black in Aqua.
//! System links use AppKit linkColor sampled in sRGB for Dark Aqua and Aqua.
//! Resolve core names once per settings snapshot. Painting only indexes the color array.

use gpui_kit::{Hsla, SharedString, rgb};
use rokan_app::theme::{Metrics, ThemeSnapshot};
use std::cell::OnceCell;

macro_rules! colors {
    ($($name:ident = $key:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum ThemeColorName { $($name,)* }

        impl ThemeColorName {
            pub const ALL: [Self; 42] = [$(Self::$name,)*];

            fn from_key(key: &str) -> Option<Self> {
                match key { $($key => Some(Self::$name),)* _ => None }
            }
        }
    };
}

colors! {
    Terminal = "terminal",
    Background = "background",
    Panel = "panel",
    Toolbar = "toolbar",
    PanelRaised = "panel_raised",
    Field = "field",
    Control = "control",
    HoverRow = "hover_row",
    HoverButton = "hover_button",
    SelectionRow = "selection_row",
    SelectionNav = "selection_nav",
    SelectionSegment = "selection_segment",
    TextSelected = "text_selected",
    Hairline = "hairline",
    Separator = "separator",
    Border = "border",
    Track = "track",
    TextTertiary = "text_tertiary",
    TextSecondary = "text_secondary",
    Text = "text",
    TextEmphasis = "text_emphasis",
    TextDisabled = "text_disabled",
    Icon = "icon",
    ButtonPrimary = "button_primary",
    StatusOk = "status_ok",
    StatusWarn = "status_warn",
    StatusAlert = "status_alert",
    StatusInfo = "status_info",
    TextAlert = "text_alert",
    ChartBlue = "chart_blue",
    ChartTeal = "chart_teal",
    Data = "data",
    DistroAlpinelinux = "distro_alpinelinux",
    DistroArchlinux = "distro_archlinux",
    DistroCentos = "distro_centos",
    DistroDebian = "distro_debian",
    DistroFedora = "distro_fedora",
    DistroLinuxmint = "distro_linuxmint",
    DistroOpensuse = "distro_opensuse",
    DistroRedhat = "distro_redhat",
    DistroRockylinux = "distro_rockylinux",
    DistroUbuntu = "distro_ubuntu",
}

pub struct Theme {
    pub(crate) tertiary_label: Hsla,
    pub(crate) accent: Hsla,
    pub(crate) link: Hsla,
    pub(crate) host_detail_separator: Hsla,
    pub(crate) input_selection: Hsla,
    pub motion: rokan_app::theme::MotionTokens,
    pub elevation: rokan_app::theme::ElevationTokens,
    pub metrics: Metrics,
    pub terminal_family: SharedString,
    pub(crate) terminal_installed: OnceCell<bool>,
    pub terminal_size: f32,
    pub(crate) connect: SharedString,
    pub(crate) more: SharedString,
    pub(crate) status_names: [SharedString; 4],
    colors: [Hsla; ThemeColorName::ALL.len()],
}

impl Theme {
    pub fn new(snapshot: &ThemeSnapshot) -> Theme {
        let mut colors = [Hsla::default(); ThemeColorName::ALL.len()];
        for color in &snapshot.colors {
            let Some(name) = ThemeColorName::from_key(&color.name) else { continue };
            let hex = u32::from_str_radix(color.hex.trim_start_matches('#'), 16).unwrap_or_default();
            colors[name as usize] = Hsla::from(rgb(hex)).opacity(color.alpha);
        }
        let separator = colors[ThemeColorName::Separator as usize];
        let dark = colors[ThemeColorName::Background as usize].l < 0.5;
        Theme {
            link: rgb(if dark { 0x419cff } else { 0x0068da }).into(),
            tertiary_label: if dark {
                Hsla::from(rgb(0xffffff)).opacity(63. / 255.)
            } else {
                Hsla::from(rgb(0)).opacity(66. / 255.)
            },
            accent: rgb(0x0578fc).into(),
            host_detail_separator: if colors[ThemeColorName::Panel as usize] == Hsla::from(rgb(0x222223)) && separator == Hsla::from(rgb(0xffffff)).opacity(0.1)
            {
                rgb(0x353636).into()
            } else {
                separator
            },
            input_selection: rgb(0x3b5d82).into(),
            motion: snapshot.motion,
            elevation: snapshot.elevation,
            metrics: snapshot.metrics.clone(),
            terminal_family: snapshot.fonts.terminal_family.clone().into(),
            terminal_installed: OnceCell::new(),
            terminal_size: snapshot.fonts.terminal_size,
            connect: rokan_app::i18n::t("ui-host-action-connect").into(),
            more: rokan_app::i18n::t("ui-more").into(),
            status_names: ["ui-state-ok", "ui-state-warn", "ui-monitor-alert", "ui-host-status-idle"].map(|key| rokan_app::i18n::t(key).into()),
            colors,
        }
    }

    pub fn color(&self, name: ThemeColorName) -> Hsla {
        self.colors[name as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::quiet;
    use gpui_kit::rgb;
    use rokan_app::backend::mock::MockScenario;

    #[test]
    fn theme_maps_all_colors() {
        let core = quiet(MockScenario::Populated { connections: 3, groups: 1 });
        let mut snapshot = core.settings().theme();
        assert_eq!(ThemeColorName::ALL.len(), 42);
        assert_eq!(snapshot.colors.len(), 42);
        let theme = Theme::new(&snapshot);
        for (name, color) in ThemeColorName::ALL.into_iter().zip(&snapshot.colors) {
            assert_eq!(ThemeColorName::from_key(&color.name), Some(name));
            let rgb = rgb(u32::from_str_radix(&color.hex[1..], 16).unwrap());
            assert_eq!(theme.color(name), Hsla::from(rgb).opacity(color.alpha));
        }
        assert_eq!(theme.color(ThemeColorName::TextAlert), Hsla::from(rgb(0xf0a887)));
        assert_eq!(theme.link, Hsla::from(rgb(0x419cff)));
        assert_eq!(theme.tertiary_label, Hsla::from(rgb(0xffffff)).opacity(63. / 255.));
        snapshot.colors.iter_mut().find(|c| c.name == "background").unwrap().hex = "#FFFFFF".into();
        let light = Theme::new(&snapshot);
        assert_eq!(light.link, Hsla::from(rgb(0x0068da)));
        assert_eq!(light.tertiary_label, Hsla::from(rgb(0)).opacity(66. / 255.));
        core.shutdown();
    }
}
