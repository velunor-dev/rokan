pub(crate) mod fail2ban;
pub(crate) mod logins;
pub(crate) mod render;
pub(crate) mod ssh;

use super::{Manager, Program, Reply, exec, file_error, files, firewall};
use rokan_collect::manage::*;
use std::{ffi::OsStr, fs, path::Path};

fn command(m: &Manager, program: Program, args: &[&str]) -> Result<String, ManageError> {
    let out = exec::run(program, &args.iter().map(OsStr::new).collect::<Vec<_>>(), m.limits.clone())?;
    if !out.status.success() {
        return Err(ManageError::Failed {
            message: String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).into_owned(),
        });
    }
    if out.truncated {
        return Err(ManageError::Invalid);
    }
    String::from_utf8(out.stdout).map_err(|_| ManageError::Invalid)
}
pub(super) fn read(path: &Path) -> Result<Option<Vec<u8>>, ManageError> {
    match files::under_parent(path, |p| {
        if !p.symlink_metadata()?.is_file() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        fs::read(p)
    }) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_error(e)),
    }
}
pub(super) fn replace(path: &Path, bytes: Option<&[u8]>) -> Result<(), ManageError> {
    match files::under_parent(path, |p| {
        let meta = match p.symlink_metadata() {
            Ok(meta) if meta.is_file() => Some(meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
            _ => return Err(std::io::ErrorKind::InvalidInput.into()),
        };
        if let Some(bytes) = bytes {
            files::atomic_write(p, bytes, meta.as_ref())
        } else {
            fs::remove_file(p)?;
            files::sync_parent(p)
        }
    }) {
        Err(e) if bytes.is_none() && e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r.map_err(file_error),
    }
}
fn local_time(value: &str, format: &std::ffi::CStr) -> Option<u64> {
    let value = std::ffi::CString::new(value).ok()?;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_isdst = -1;
        let end = libc::strptime(value.as_ptr(), format.as_ptr(), &mut tm);
        if end.is_null() || *end != 0 {
            return None;
        }
        libc::mktime(&mut tm).try_into().ok()
    }
}

pub(super) fn dispatch(m: &Manager, req: ManageRequest) -> Reply {
    use ManageRequest::*;
    let _guard = m.security_write.try_lock().map_err(|_| ManageError::Busy)?;
    m.limits.check()?;
    match req {
        SecurityState => ManageReply::Data {
            data: rokan_collect::security::SecurityState {
                installer: super::packages::installer(&m.limits),
                fail2ban: fail2ban::state(m)?,
                ssh: ssh::read(m).ok(),
            },
            truncated: false,
        }
        .encode(),
        SecurityBans { rule } => {
            let data = fail2ban::bans(m, rule.as_deref())?;
            ManageReply::Data {
                truncated: data.truncated,
                data,
            }
            .encode()
        }
        SecurityUnban { address } => {
            fail2ban::unban(m, &address)?;
            ManageReply::Data { data: (), truncated: false }.encode()
        }
        _ => ManageReply::Data {
            data: fail2ban::update(m, req)?,
            truncated: false,
        }
        .encode(),
    }
}
