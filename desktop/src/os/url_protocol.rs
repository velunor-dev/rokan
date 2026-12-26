//! Per-user URL registration is deferred until a real login. Smoke needs the
//! RegCreateKeyExW disposition so it only writes to and deletes fresh keys.
use super::installation::{COMMAND, PROTOCOL, protocol_command, register_protocol};
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_registry::{CURRENT_USER, Key, Type};
use windows_sys::Win32::System::Registry::*;

pub fn register() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    CURRENT_USER
        .create(PROTOCOL)
        .and_then(|key| register_protocol(&key, &key.create(COMMAND)?, &exe))
        .map_err(io::Error::other)
}

pub fn unregister() -> io::Result<()> {
    CURRENT_USER.remove_tree(PROTOCOL).map_err(io::Error::other)
}

fn fresh_key(path: &str) -> io::Result<Option<Key>> {
    let path: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut key = null_mut();
    let mut disposition = 0;
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            null(),
            0,
            KEY_READ | KEY_WRITE,
            null(),
            &mut key,
            &mut disposition,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let key = unsafe { Key::from_raw(key) };
    Ok((disposition == REG_CREATED_NEW_KEY).then_some(key))
}

pub fn smoke() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let scratch;
    let (key, path) = if let Some(key) = fresh_key(PROTOCOL)? {
        (key, PROTOCOL)
    } else {
        scratch = format!("{PROTOCOL}-smoke-{}", std::process::id());
        (fresh_key(&scratch)?.ok_or(io::ErrorKind::AlreadyExists)?, scratch.as_str())
    };
    let result = (|| {
        register_protocol(&key, &key.create(COMMAND).map_err(io::Error::other)?, &exe).map_err(io::Error::other)?;
        let command = key.open(COMMAND).map_err(io::Error::other)?;
        if command.get_type("").map_err(io::Error::other)? != Type::String || command.get_hstring("").map_err(io::Error::other)? != protocol_command(&exe) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    })();
    drop(key);
    result.and(CURRENT_USER.remove_tree(path).map_err(io::Error::other))
}
