//! Publish complete files by rename. Sync the containing directory after each change
//! so a successful return also covers the directory entry. Apply ownership before mode
//! on the open descriptor. Walk managed directories from a trusted descriptor.
//! On Linux, pin the checked parent through procfs for the whole operation.
//! Native macOS rejects site requests. Fixtures trust their temporary root.
//! Process fixtures run with an explicit dot layout. Agent startup checks the
//! working directory's owner and mode before any managed operation.
//! The site owner receives the public leaf only after index creation. `exchange` swaps
//! two names in one step, so that neither is ever missing. For tests that have to act
//! at a certain point, `hold` marks `path.holding` and waits while `path.hold` exists.

use std::ffi::{CStr, CString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, fchown};
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use super::file_error;
use libc::{gid_t, uid_t};
use rokan_collect::manage::ManageError;

#[cfg(test)]
pub(super) fn hold(path: &Path) {
    while path.with_extension("hold").exists() {
        let _ = File::create(path.with_extension("holding"));
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

pub(crate) fn sync_parent(path: &Path) -> io::Result<()> {
    #[cfg(test)]
    hold(path);
    #[cfg(test)]
    if path.with_extension("fail-sync").exists() {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?.sync_all()
}

pub(crate) fn private_dir(path: &Path) -> Result<(), ManageError> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => sync_parent(path).map_err(file_error),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let meta = path.symlink_metadata().map_err(file_error)?;
            if !meta.is_dir() || meta.mode() & 0o077 != 0 {
                return Err(ManageError::Invalid);
            }
            Ok(())
        }
        Err(e) => Err(file_error(e)),
    }
}

pub(super) fn create(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(path)
}

pub(crate) fn atomic_write(path: &Path, content: &[u8], meta: Option<&Metadata>) -> io::Result<()> {
    #[cfg(test)]
    if path.with_extension("fail-write").exists() {
        return Err(io::Error::from_raw_os_error(libc::ENOSPC));
    }
    let mode = meta.map_or(0o600, |m| m.mode() & 0o7777);
    publish(path, content, mode, meta.map(|m| (m.uid(), m.gid())), false)?;
    sync_parent(path)
}

pub(crate) fn permissions(file: &File, mode: u32, owner: Option<(uid_t, gid_t)>) -> io::Result<()> {
    if let Some((uid, gid)) = owner {
        let current = file.metadata()?;
        if (current.uid(), current.gid()) != (uid, gid) {
            fchown(file, Some(uid), Some(gid))?;
        }
    }
    file.set_permissions(fs::Permissions::from_mode(mode))?;
    file.sync_all()
}

pub(super) fn open_at(dir: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let flags = flags | libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

pub(super) fn walk(path: &Path, create: Option<u32>) -> io::Result<File> {
    #[cfg(not(test))]
    let (base, uid) = if path.starts_with(".") {
        (std::path::PathBuf::from("."), unsafe { libc::geteuid() })
    } else {
        (std::path::PathBuf::from("/"), 0)
    };
    #[cfg(test)]
    let (base, uid) = {
        let tmp = std::env::temp_dir();
        (if path.starts_with(&tmp) { tmp } else { tmp.canonicalize()? }, unsafe { libc::geteuid() })
    };
    let invalid = io::ErrorKind::InvalidInput;
    let mut dir = File::open(&base)?;
    for part in path.strip_prefix(&base).map_err(|_| invalid)?.components() {
        let Component::Normal(name) = part else { return Err(invalid.into()) };
        let name = CString::new(name.as_encoded_bytes())?;
        let open = || open_at(&dir, &name, libc::O_DIRECTORY);
        let next = match open() {
            Err(e) if e.kind() == io::ErrorKind::NotFound && create.is_some() => {
                if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                let new = open()?;
                permissions(&new, create.unwrap_or(0o700), None)?;
                dir.sync_all()?;
                new
            }
            result => result?,
        };
        let meta = next.metadata()?;
        if meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        dir = next;
    }
    Ok(dir)
}

pub(super) fn trusted(path: &Path) -> io::Result<File> {
    walk(path, None)
}

pub(super) fn under_parent<T>(path: &Path, operation: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    let parent = trusted(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    #[cfg(target_os = "linux")]
    let pinned = std::path::PathBuf::from(format!("/proc/self/fd/{}", parent.as_raw_fd())).join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
    #[cfg(target_os = "linux")]
    let path = pinned.as_path();
    let result = operation(path);
    drop(parent);
    result
}

fn rename_with(from: &Path, to: &Path, flag: libc::c_uint) -> io::Result<()> {
    let from = CString::new(from.as_os_str().as_encoded_bytes())?;
    let to = CString::new(to.as_os_str().as_encoded_bytes())?;
    #[cfg(target_os = "linux")]
    let result = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), flag) };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), flag) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

pub(super) fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let flag = libc::RENAME_EXCHANGE;
    #[cfg(target_os = "macos")]
    let flag = libc::RENAME_SWAP;
    rename_with(a, b, flag)
}

pub(super) fn publish(path: &Path, content: &[u8], mode: u32, owner: Option<(uid_t, gid_t)>, exclusive: bool) -> io::Result<File> {
    let temp = path.with_file_name(format!(".rokan-{}-{}", std::process::id(), timestamp()));
    let mut file = create(&temp)?;
    let result = (|| {
        file.write_all(content)?;
        permissions(&file, mode, owner)?;
        if exclusive {
            #[cfg(target_os = "linux")]
            let flag = libc::RENAME_NOREPLACE;
            #[cfg(target_os = "macos")]
            let flag = libc::RENAME_EXCL;
            rename_with(&temp, path, flag)?;
        } else {
            fs::rename(&temp, path)?;
        }
        Ok(file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(super) fn write_mode(path: &Path, content: &[u8], mode: u32, owner: Option<(uid_t, gid_t)>) -> io::Result<()> {
    under_parent(path, |p| {
        publish(p, content, mode, owner, false)?;
        sync_parent(p)
    })
}

pub(super) fn create_new(path: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    under_parent(path, |p| {
        publish(p, content, mode, None, true)?;
        sync_parent(p)
    })
}

pub(super) fn dir_mode(path: &Path, mode: u32, owner: Option<(uid_t, gid_t)>) -> io::Result<()> {
    let dir = walk(path, Some(mode))?;
    permissions(&dir, mode, owner)
}

pub(super) fn timestamp() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn explicit_modes_survive_private_umask() {
        if std::env::var_os("ROKAN_UMASK_CHILD").is_none() {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "manage::files::tests::explicit_modes_survive_private_umask"])
                .env("ROKAN_UMASK_CHILD", "1")
                .status()
                .unwrap();
            assert!(result.success());
            return;
        }
        crate::umask();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("www/example");
        dir_mode(&dir, 0o755, None).unwrap();
        assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o755);
        assert_eq!(tmp.path().metadata().unwrap().mode() & 0o777, 0o700);
        let path = dir.join("index.html");
        create_new(&path, b"old", 0o644).unwrap();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o644);
        write_mode(&path, b"new", 0o644, None).unwrap();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o644);
        assert_eq!(fs::read(path).unwrap(), b"new");
    }

    #[test]
    fn exclusive_creation_preserves_files_and_links() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        let link = tmp.path().join("link");
        let dangling = tmp.path().join("dangling");
        fs::write(&file, "old").unwrap();
        symlink(&file, &link).unwrap();
        symlink("missing", &dangling).unwrap();
        for path in [&file, &link, &dangling] {
            assert_eq!(create_new(path, b"new", 0o644).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(link.read_link().unwrap(), file);
        assert_eq!(dangling.read_link().unwrap(), Path::new("missing"));
        assert!(!dangling.exists());
    }
}

#[test]
fn interrupted_exclusive_write_never_publishes_partial_file() {
    if std::env::var_os("ROKAN_SHORT_FILE").is_none() {
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "manage::files::interrupted_exclusive_write_never_publishes_partial_file"])
                .env("ROKAN_SHORT_FILE", "1")
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("target");
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &libc::rlimit { rlim_cur: 1, rlim_max: 1 }), 0);
    }
    assert!(create_new(&path, b"long", 0o600).is_err());
    assert!(!path.exists());
}
