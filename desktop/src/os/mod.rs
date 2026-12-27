#[cfg(windows)]
pub(crate) mod installation;
#[cfg(target_os = "linux")]
#[path = "installation_linux.rs"]
pub(crate) mod installation;
pub mod instance;

use std::path::PathBuf;

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub fn locale() -> Option<String> {
    objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .map(|language| language.to_string())
}

#[cfg(windows)]
pub fn locale() -> Option<String> {
    use windows_sys::Win32::{Globalization::GetUserDefaultLocaleName, System::SystemServices::LOCALE_NAME_MAX_LENGTH};
    let mut name = [0; LOCALE_NAME_MAX_LENGTH as usize];
    let len = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    (len > 1).then(|| String::from_utf16_lossy(&name[..len as usize - 1]))
}

#[cfg(target_os = "linux")]
pub fn locale() -> Option<String> {
    locale_in(|name| std::env::var(name).ok())
}

#[cfg(any(target_os = "linux", test))]
fn locale_in(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(|name| {
        let value = var(name)?;
        let locale = value.split([':', '.', '@']).next()?;
        (!matches!(locale, "" | "C" | "POSIX")).then(|| locale.replace('_', "-"))
    })
}

#[test]
fn locale_from_the_environment() {
    for (vars, expected) in [
        (&[("LANG", "zh_CN.UTF-8")][..], Some("zh-CN")),
        (&[("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "ja_JP.UTF-8")], Some("ja-JP")),
        (&[("LANG", "en_US"), ("LC_MESSAGES", "ja_JP"), ("LC_ALL", "ru_RU")], Some("ru-RU")),
        (&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "zh_CN:en")], Some("zh-CN")),
        (&[("LANG", "ko_KR.UTF-8"), ("LANGUAGE", "")], Some("ko-KR")),
        (&[("LANG", "sr_RS.UTF-8@latin")], Some("sr-RS")),
        (&[("LANG", "de_DE@euro")], Some("de-DE")),
        (&[("LANG", "en_US.UTF-8"), ("LC_ALL", "C.UTF-8")], Some("en-US")),
        (&[("LANG", "C")], None),
        (&[("LANG", "POSIX")], None),
        (&[], None),
    ] {
        let found = locale_in(|name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string()));
        assert_eq!(found.as_deref(), expected, "{vars:?}");
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn region_name(code: &str) -> Option<String> {
    use objc2_foundation::{NSLocale, NSString};
    NSLocale::currentLocale()
        .localizedStringForCountryCode(&NSString::from_str(code))
        .map(|name| name.to_string())
}

#[cfg(windows)]
pub(crate) fn region_name(code: &str) -> Option<String> {
    use windows_sys::Win32::Globalization::{GEO_FRIENDLYNAME, GetGeoInfoEx};
    let [a, b] = code.as_bytes() else { return None };
    let region = [u16::from(*a), u16::from(*b), 0];
    let len = unsafe { GetGeoInfoEx(region.as_ptr(), GEO_FRIENDLYNAME, std::ptr::null_mut(), 0) };
    if len <= 1 {
        return None;
    }
    let mut name = vec![0; len as usize];
    let written = unsafe { GetGeoInfoEx(region.as_ptr(), GEO_FRIENDLYNAME, name.as_mut_ptr(), len) };
    (written > 1).then(|| String::from_utf16_lossy(&name[..written as usize - 1]))
}

/// GPUI draws every weight as regular when it picks a font by itself, so it gets the name of one that is installed: the
/// interface font of the desktop, or else the sans-serif one fontconfig is set to.
#[cfg(target_os = "linux")]
pub(crate) fn ui_font() -> Option<String> {
    static FONT: std::sync::LazyLock<Option<String>> = std::sync::LazyLock::new(|| {
        let set = ask("gsettings", &["get", "org.gnome.desktop.interface", "font-name"]).unwrap_or_default();
        installed_font(&font_pattern(&set))
    });
    FONT.clone()
}

#[cfg(target_os = "linux")]
fn installed_font(pattern: &str) -> Option<String> {
    ask("fc-match", &["--format=%{family[0]}", pattern])
}

#[cfg(target_os = "linux")]
fn ask(program: &str, args: &[&str]) -> Option<String> {
    let answer = std::process::Command::new(program).args(args).output().ok()?;
    answer.status.success().then(|| String::from_utf8(answer.stdout).ok())?
}

/// The setting is a quoted Pango name such as `'Noto Sans, 10'`: a family and a size.
#[cfg(any(target_os = "linux", test))]
fn font_pattern(setting: &str) -> String {
    let family = setting.trim().trim_matches('\'').rsplit_once(' ').map_or("", |(family, _)| family);
    let family = family.trim_end_matches([',', ' ']).replace('-', "\\-");
    if family.is_empty() {
        "sans-serif".into()
    } else {
        format!("{family},sans-serif")
    }
}

#[test]
fn font_pattern_from_the_desktop_setting() {
    for (setting, pattern) in [
        ("'Ubuntu 11'\n", "Ubuntu,sans-serif"),
        ("'Noto Sans,  10'\n", "Noto Sans,sans-serif"),
        ("'Some-Font 10.5'\n", "Some\\-Font,sans-serif"),
        ("", "sans-serif"),
    ] {
        assert_eq!(font_pattern(setting), pattern);
    }
}

/// The fonts for Han text, kana and Hangul in the forms of the interface language, or of the system's if the interface
/// has none. Left to itself, GPUI takes any font that has the exact weight, even a serif one.
#[cfg(target_os = "linux")]
pub(crate) fn han_fonts(interface: &str) -> Vec<String> {
    static FONTS: std::sync::Mutex<Vec<(&str, Vec<String>)>> = std::sync::Mutex::new(vec![]);
    let (lang, noto) = han_forms(interface, &locale().unwrap_or_default());
    let mut known = FONTS.lock().unwrap();
    if let Some((_, fonts)) = known.iter().find(|(known, _)| *known == lang) {
        return fonts.clone();
    }
    let fonts: Vec<_> = [noto.to_owned()]
        .into_iter()
        .chain(installed_font(&format!("sans-serif:lang={lang}")))
        .collect();
    known.push((lang, fonts.clone()));
    fonts
}

/// What fontconfig calls the language, and its Noto font: fontconfig may choose one with the forms of another language.
#[cfg(any(target_os = "linux", test))]
fn han_forms(interface: &str, system: &str) -> (&'static str, &'static str) {
    for tag in [interface, system] {
        let mut parts = tag.split(['-', '_']);
        match parts.next() {
            Some("ja") => return ("ja", "Noto Sans CJK JP"),
            Some("ko") => return ("ko", "Noto Sans CJK KR"),
            Some("zh") => {
                let parts: Vec<_> = parts.collect();
                let has = |names: [&str; 2]| parts.iter().any(|part| names.contains(part));
                return if has(["HK", "MO"]) {
                    ("zh-hk", "Noto Sans CJK HK")
                } else if has(["Hant", "TW"]) {
                    ("zh-tw", "Noto Sans CJK TC")
                } else {
                    ("zh-cn", "Noto Sans CJK SC")
                };
            }
            _ => {}
        }
    }
    ("zh-cn", "Noto Sans CJK SC")
}

#[test]
fn han_forms_follow_the_interface_then_the_system() {
    for (interface, system, lang) in [
        ("zh-Hans", "ja-JP", "zh-cn"),
        ("ja", "zh-CN", "ja"),
        ("ko", "en-US", "ko"),
        ("en", "ja-JP", "ja"),
        ("en", "zh-TW", "zh-tw"),
        ("ru", "zh-Hant-HK", "zh-hk"),
        ("en", "zh-Hant", "zh-tw"),
        ("en", "zh-CN", "zh-cn"),
        ("ru", "ru-RU", "zh-cn"),
    ] {
        assert_eq!(han_forms(interface, system).0, lang, "{interface} {system}");
    }
}

// Linux names no regions; the caller shows the code.
#[cfg(target_os = "linux")]
pub(crate) fn region_name(_: &str) -> Option<String> {
    None
}

pub mod lock_triggers;
pub mod open;

#[cfg(windows)]
pub(crate) mod autostart;
#[cfg(target_os = "linux")]
#[path = "autostart_linux.rs"]
pub(crate) mod autostart;
#[cfg(windows)]
pub(crate) mod clipboard;
#[cfg(windows)]
pub(crate) mod ime;
#[cfg(target_os = "linux")]
pub(crate) mod notifications;
#[cfg(windows)]
pub mod toast;
#[cfg(windows)]
pub(crate) mod tray;
#[cfg(target_os = "linux")]
#[path = "tray_linux.rs"]
pub(crate) mod tray;
#[cfg(windows)]
pub mod url_protocol;
