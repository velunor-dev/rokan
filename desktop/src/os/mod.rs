#[cfg(windows)]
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

pub mod lock_triggers;
pub mod open;

#[cfg(windows)]
pub(crate) mod autostart;
#[cfg(windows)]
pub(crate) mod clipboard;
#[cfg(windows)]
pub(crate) mod ime;
#[cfg(windows)]
pub mod toast;
#[cfg(windows)]
pub(crate) mod tray;
#[cfg(windows)]
pub mod url_protocol;
