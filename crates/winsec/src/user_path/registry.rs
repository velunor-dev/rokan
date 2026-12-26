//! Read unexpanded UTF-16. Retain the original bytes, type and absence so the
//! disposable Windows smoke can restore even a non-terminated REG_SZ exactly.

use super::{path_with, path_without};
use std::{
    io,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows_sys::w;

#[derive(PartialEq, Eq)]
pub struct UserPath(Option<(REG_VALUE_TYPE, Vec<u8>)>);

struct Environment(HKEY);

impl Drop for Environment {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn environment(access: REG_SAM_FLAGS) -> io::Result<Environment> {
    let mut key = null_mut();
    check(unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w!("Environment"), 0, access, &mut key) })?;
    Ok(Environment(key))
}

impl UserPath {
    pub fn read() -> io::Result<Self> {
        let key = environment(KEY_QUERY_VALUE)?;
        let mut kind = REG_VALUE_TYPE::default();
        let mut size = 0;
        unsafe {
            let status = RegQueryValueExW(key.0, w!("Path"), null(), &mut kind, null_mut(), &mut size);
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(Self(None));
            }
            check(status)?;
            let mut bytes = vec![0; size as usize];
            check(RegQueryValueExW(key.0, w!("Path"), null(), &mut kind, bytes.as_mut_ptr(), &mut size))?;
            bytes.truncate(size as usize);
            Ok(Self(Some((kind, bytes))))
        }
    }

    pub fn text(&self) -> io::Result<String> {
        let Some((kind, bytes)) = &self.0 else { return Ok(String::new()) };
        let (pairs, tail) = bytes.as_chunks::<2>();
        if !matches!(*kind, REG_SZ | REG_EXPAND_SZ) || !tail.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        if words.last() == Some(&0) {
            words.pop();
        }
        if words.contains(&0) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        String::from_utf16(&words).map_err(|_| io::ErrorKind::InvalidData.into())
    }

    pub fn write(&self) -> io::Result<()> {
        let key = environment(KEY_SET_VALUE)?;
        unsafe {
            check(match &self.0 {
                Some((kind, bytes)) => RegSetValueExW(key.0, w!("Path"), 0, *kind, bytes.as_ptr(), bytes.len() as u32),
                None => RegDeleteValueW(key.0, w!("Path")),
            })?;
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                w!("Environment") as isize,
                SMTO_ABORTIFHUNG,
                5000,
                null_mut(),
            );
        }
        Ok(())
    }
}

fn directory(dir: &Path) -> io::Result<&str> {
    dir.to_str()
        .filter(|s| !s.is_empty() && !s.contains([';', '\0']))
        .ok_or(io::ErrorKind::InvalidInput.into())
}

pub fn contains(dir: &Path) -> io::Result<bool> {
    let dir = directory(dir)?;
    Ok(UserPath::read()?.text()?.split(';').any(|entry| super::same_dir(entry, dir)))
}

fn update(dir: &Path, edit: fn(&str, &str) -> Option<String>) -> io::Result<()> {
    let dir = directory(dir)?;
    if let Some(value) = edit(&UserPath::read()?.text()?, dir) {
        let bytes = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        UserPath(Some((REG_EXPAND_SZ, bytes))).write()?;
    }
    Ok(())
}

pub fn add(dir: &Path) -> io::Result<()> {
    update(dir, path_with)
}

pub fn remove(dir: &Path) -> io::Result<()> {
    update(dir, path_without)
}
