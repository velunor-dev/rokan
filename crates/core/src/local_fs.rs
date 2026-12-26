//! Unix callers sync directories at their original commit points. Windows flushes
//! writable files and requests write-through on the move itself.

use std::fs;
use std::io;
use std::path::Path;

#[cfg(not(windows))]
pub fn sync_dir(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(windows)]
pub fn sync_dir(_: &Path) -> io::Result<()> {
    Ok(())
}

pub fn sync_file(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let file = fs::File::options().write(true).open(path)?;
    #[cfg(not(windows))]
    let file = fs::File::open(path)?;
    file.sync_all()
}

#[cfg(not(windows))]
pub fn rename_durable(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
pub fn rename_durable(from: &Path, to: &Path) -> io::Result<()> {
    use rokan_winsec::wide_path;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};

    let (from, to) = (wide_path(from)?, wide_path(to)?);
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut delay = Duration::from_millis(10);
    loop {
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || !error.raw_os_error().is_some_and(retryable) {
            return Err(error);
        }
        std::thread::sleep(delay.min(remaining));
        delay *= 2;
    }
}

#[cfg(any(windows, test))]
pub(crate) fn retryable(os_error: i32) -> bool {
    matches!(os_error, 5 | 32 | 33)
}

#[test]
fn rename_retries_only_sharing_errors() {
    for code in [5, 32, 33, 2, 3, 80, 183] {
        assert_eq!(retryable(code), [5, 32, 33].contains(&code), "{code}");
    }
}

#[cfg(unix)]
#[test]
fn unix_durable_calls_match_std() {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("new");
    let to = dir.path().join("old");
    fs::write(&from, "new").unwrap();
    fs::write(&to, "old").unwrap();
    fs::set_permissions(&from, Permissions::from_mode(0o400)).unwrap();
    sync_file(&from).unwrap();
    rename_durable(&from, &to).unwrap();
    sync_dir(dir.path()).unwrap();
    assert_eq!(fs::read(&to).unwrap(), b"new");
    assert!(!from.exists());
}
