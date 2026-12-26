//! Services of Windows in the words systemd uses, so that a client needs no second vocabulary. A service that stopped
//! with an error has failed. ERROR_SERVICE_NEVER_STARTED is no error.
//!
//! The service manager fills at most 256 KB at a time and says where to go on. Its records hold pointers into the same
//! buffer, which is aligned to 8 bytes and outlives every read of them. A configuration takes 8 KB at most. Some
//! protected services do not show theirs, and their start type stays empty. `text` takes a pointer to text that ends
//! with 0, or null.

use std::io;
use std::ptr::null;

use rokan_collect::manage::{ManageError, Scope, Service};
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SERVICE_NEVER_STARTED};
use windows_sys::Win32::System::Services::*;
use windows_sys::core::PCWSTR;

const RECORDS: usize = 64 << 10;
const CONFIGURATION: usize = 8 << 10;

pub(super) struct Handle(SC_HANDLE);

impl Handle {
    pub(super) fn new(handle: SC_HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }

    pub(super) fn manager(access: u32) -> io::Result<Self> {
        Self::new(unsafe { OpenSCManagerW(null(), null(), access) })
    }

    pub(super) fn raw(&self) -> SC_HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

pub(super) fn list() -> Result<Vec<Service>, ManageError> {
    read().map_err(|error| {
        crate::log(format_args!("rokan-agent: services: {error}"));
        ManageError::UNAVAILABLE
    })
}

fn read() -> io::Result<Vec<Service>> {
    let manager = Handle::manager(SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut records = vec![0u64; RECORDS / 8];
    let mut services = Vec::new();
    let mut resume = 0;
    loop {
        let (mut needed, mut count) = (0, 0);
        let done = unsafe {
            EnumServicesStatusExW(
                manager.raw(),
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                records.as_mut_ptr().cast(),
                RECORDS as u32,
                &mut needed,
                &mut count,
                &mut resume,
                null(),
            )
        } != 0;
        let error = io::Error::last_os_error();
        if !done && error.raw_os_error() != Some(ERROR_MORE_DATA as i32) {
            return Err(error);
        }
        let rows = unsafe { std::slice::from_raw_parts(records.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) };
        services.extend(rows.iter().map(|row| {
            let status = &row.ServiceStatusProcess;
            let (active, sub) = state(status.dwCurrentState, status.dwWin32ExitCode);
            Service {
                scope: Scope::System,
                unit: unsafe { text(row.lpServiceName) },
                active: active.into(),
                sub: sub.into(),
                unit_file_state: start_type(&manager, row.lpServiceName).map_or("", start).into(),
                description: unsafe { text(row.lpDisplayName) },
            }
        }));
        if done {
            return Ok(services);
        }
    }
}

fn start_type(manager: &Handle, name: PCWSTR) -> Option<SERVICE_START_TYPE> {
    let service = Handle::new(unsafe { OpenServiceW(manager.raw(), name, SERVICE_QUERY_CONFIG) }).ok()?;
    configuration(&service, |configuration| configuration.dwStartType).ok()
}

pub(super) fn configuration<T>(service: &Handle, read: impl FnOnce(&QUERY_SERVICE_CONFIGW) -> T) -> io::Result<T> {
    let mut buffer = [0u64; CONFIGURATION / 8];
    let mut needed = 0;
    if unsafe { QueryServiceConfigW(service.raw(), buffer.as_mut_ptr().cast(), CONFIGURATION as u32, &mut needed) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(read(unsafe { &*buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>() }))
}

pub(super) unsafe fn text(start: *const u16) -> String {
    if start.is_null() {
        return String::new();
    }
    unsafe {
        let length = (0..).take_while(|&at| *start.add(at) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(start, length))
    }
}

fn state(state: SERVICE_STATUS_CURRENT_STATE, code: u32) -> (&'static str, &'static str) {
    match state {
        SERVICE_RUNNING => ("active", "running"),
        SERVICE_START_PENDING => ("activating", "start"),
        SERVICE_STOP_PENDING => ("deactivating", "stop"),
        SERVICE_PAUSED | SERVICE_PAUSE_PENDING | SERVICE_CONTINUE_PENDING => ("active", "paused"),
        _ if code == 0 || code == ERROR_SERVICE_NEVER_STARTED => ("inactive", "dead"),
        _ => ("failed", "failed"),
    }
}

fn start(kind: SERVICE_START_TYPE) -> &'static str {
    match kind {
        SERVICE_AUTO_START => "enabled",
        SERVICE_DEMAND_START => "manual",
        SERVICE_DISABLED => "disabled",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_map_to_the_shared_words() {
        for (current, code, words) in [
            (SERVICE_RUNNING, 0, ("active", "running")),
            (SERVICE_STOPPED, 0, ("inactive", "dead")),
            (SERVICE_STOPPED, 1077, ("inactive", "dead")),
            (SERVICE_STOPPED, 1066, ("failed", "failed")),
            (SERVICE_START_PENDING, 0, ("activating", "start")),
            (SERVICE_STOP_PENDING, 0, ("deactivating", "stop")),
            (SERVICE_PAUSED, 0, ("active", "paused")),
            (SERVICE_PAUSE_PENDING, 0, ("active", "paused")),
            (SERVICE_CONTINUE_PENDING, 0, ("active", "paused")),
        ] {
            assert_eq!(state(current, code), words, "{current} {code}");
        }
        for (kind, word) in [
            (SERVICE_AUTO_START, "enabled"),
            (SERVICE_DEMAND_START, "manual"),
            (SERVICE_DISABLED, "disabled"),
        ] {
            assert_eq!(start(kind), word);
        }
    }
}
