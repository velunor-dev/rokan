//! A plugin's icon is known by its content, because the window caches what a path has drawn and an update can change it.
use gpui_kit::{AssetSource, Hsla, Pixels, Result, SharedString, Styled as _, svg};
use rokan_app::icons::Icon;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::{LazyLock, Mutex};

static PATHS: LazyLock<[SharedString; Icon::ALL.len()]> = LazyLock::new(|| Icon::ALL.map(|icon| format!("icons/{}.svg", icon.file()).into()));

type Layer = (SharedString, rokan_app::icon_motion::IconPart);
pub static ACTS: LazyLock<[Vec<Layer>; Icon::ALL.len()]> = LazyLock::new(|| {
    Icon::ALL.map(|icon| {
        rokan_app::icon_motion::icon_motion(icon)
            .into_iter()
            .enumerate()
            .map(|(i, part)| (format!("parts/{}-{i}.svg", icon.file()).into(), part))
            .collect()
    })
});

static PLUGINS: Mutex<BTreeMap<SharedString, String>> = Mutex::new(BTreeMap::new());

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("plugins/") {
            return Ok(PLUGINS.lock().unwrap().get(path).map(|svg| Cow::Owned(svg.clone().into_bytes())));
        }
        if let Some(name) = path.strip_prefix("distributions/") {
            return Ok(distribution(name).map(|(_, _, bytes)| Cow::Borrowed(bytes)));
        }
        if path.starts_with("parts/") {
            return Ok(ACTS
                .iter()
                .flatten()
                .find(|(name, _)| name.as_ref() == path)
                .map(|(_, part)| Cow::Borrowed(part.svg.as_slice())));
        }
        Ok(PATHS.iter().position(|p| p.as_ref() == path).map(|i| Cow::Borrowed(Icon::ALL[i].svg())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(PATHS.iter().filter(|p| p.starts_with(path)).cloned().collect())
    }
}

pub fn plugin(svg: &str) -> SharedString {
    let mut hash = DefaultHasher::new();
    svg.hash(&mut hash);
    let path = SharedString::from(format!("plugins/{:x}.svg", hash.finish()));
    PLUGINS.lock().unwrap().entry(path.clone()).or_insert_with(|| svg.to_owned());
    path
}

pub fn icon(icon: Icon, size: Pixels, color: Hsla) -> gpui_kit::Svg {
    svg().path(PATHS[icon as usize].clone()).size(size).text_color(color)
}

pub fn logo(id: &str, size: Pixels, theme: &crate::theme::Theme) -> Option<gpui_kit::Svg> {
    let (path, tint, _) = distribution(id)?;
    Some(svg().path(path).size(size).flex_none().text_color(theme.color(tint)))
}

fn distribution(id: &str) -> Option<(&'static str, crate::theme::ThemeColorName, &'static [u8])> {
    use crate::theme::ThemeColorName::*;
    macro_rules! asset {
        ($name:literal, $color:ident) => {
            Some((
                concat!("distributions/", $name),
                $color,
                include_bytes!(concat!("../../apple/RokanKit/Sources/RokanViews/Resources/Distributions/", $name, ".svg")),
            ))
        };
    }
    match id {
        "ubuntu" => asset!("ubuntu", DistroUbuntu),
        "windows" => Some(("distributions/windows", Icon, include_bytes!("../res/windows.svg"))),
        "debian" => asset!("debian", DistroDebian),
        "centos" => asset!("centos", DistroCentos),
        "almalinux" => asset!("almalinux", Icon),
        "fedora" => asset!("fedora", DistroFedora),
        "linuxmint" => asset!("linuxmint", DistroLinuxmint),
        "rocky" | "rockylinux" => asset!("rockylinux", DistroRockylinux),
        "rhel" | "redhat" => asset!("redhat", DistroRedhat),
        "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" => asset!("opensuse", DistroOpensuse),
        "arch" | "archlinux" => asset!("archlinux", DistroArchlinux),
        "alpine" | "alpinelinux" => asset!("alpinelinux", DistroAlpinelinux),
        _ => None,
    }
}
