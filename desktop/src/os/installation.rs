//! Shared by setup and the desktop. Use shell locations even for redirected user profiles.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{GUID, HSTRING},
};
use windows_registry::{Key, Result};

pub const AUMID: &str = if cfg!(debug_assertions) { "dev.rokan.Rokan.Dev" } else { "dev.rokan.Rokan" };
pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const PROTOCOL: &str = r"Software\Classes\rokan";
pub const COMMAND: &str = r"shell\open\command";

pub fn folder(id: &GUID) -> windows::core::Result<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let value = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.as_ptr().cast()));
        Ok(value.into())
    }
}

pub fn local_data() -> windows::core::Result<PathBuf> {
    folder(&FOLDERID_LocalAppData)
}

pub fn install_dir(local: &Path) -> PathBuf {
    local.join(r"Programs\Rokan")
}

pub fn optional<T>(value: Result<T>) -> Result<Option<T>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn remove_run(root: &Key, path: &str) -> Result<()> {
    if let Some(run) = optional(root.options().write().open(path))? {
        optional(run.remove_value("Rokan"))?;
    }
    Ok(())
}

pub fn protocol_command(exe: &Path) -> HSTRING {
    let mut command = OsString::from("\"");
    command.push(exe);
    command.push("\" \"%1\"");
    HSTRING::from(&command)
}

pub fn register_protocol(protocol: &Key, command: &Key, exe: &Path) -> Result<()> {
    command.set_hstring("", &protocol_command(exe))?;
    protocol.set_string("", "URL:Rokan")?;
    protocol.set_string("URL Protocol", "")
}
