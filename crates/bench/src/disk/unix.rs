//! Pin directory descriptors and unlink before the first write. Cleanup recognizes only
//! benchmark files with numeric IDs under the user's private default directory, never a redirected cache.

use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{PREFIX, Skip, check_space};

fn open_at(parent: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}

fn unlink(parent: &File, name: &CStr, file: &File, flags: libc::c_int) -> io::Result<()> {
    let meta = file.metadata()?;
    let mut stat = MaybeUninit::uninit();
    if unsafe { libc::fstatat(parent.as_raw_fd(), name.as_ptr(), stat.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    if stat.st_dev != meta.dev() as libc::dev_t || stat.st_ino != meta.ino() as libc::ino_t {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn clean(dir: &Path, caller: libc::uid_t) {
    clean_as(dir, unsafe { libc::geteuid() }, caller);
}

fn clean_as(dir: &Path, owner: libc::uid_t, caller: libc::uid_t) {
    let Some(home) = dir.parent().and_then(Path::parent) else { return };
    if dir != home.join(".cache/rokan-bench") {
        return;
    }
    let Ok(base) = File::open(home) else { return };
    let Ok(cache) = open_at(&base, c".cache", libc::O_DIRECTORY) else { return };
    let Ok(folder) = open_at(&cache, c"rokan-bench", libc::O_DIRECTORY) else {
        return;
    };
    let private = |file: &File, mask| file.metadata().is_ok_and(|m| (m.uid() == owner || m.uid() == caller) && m.mode() & mask == 0);
    if !private(&base, 0o022) || !private(&cache, 0o022) || !private(&folder, 0o077) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix(PREFIX)?.strip_suffix(".tmp")) else {
            continue;
        };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(name) = CString::new(name.as_encoded_bytes()) else { continue };
        if let Ok(file) = open_at(&folder, &name, libc::O_RDONLY | libc::O_NONBLOCK)
            && file.metadata().is_ok_and(|m| m.is_file() && m.nlink() == 1)
            && private(&file, 0o077)
        {
            let _ = unlink(&folder, &name, &file, 0);
        }
    }
    let _ = unlink(&cache, c"rokan-bench", &folder, libc::AT_REMOVEDIR);
}

#[derive(Default)]
struct Created(Vec<(File, CString, File)>);

impl Created {
    fn directory(&mut self, path: &Path) -> io::Result<File> {
        let mut missing = Vec::new();
        let mut path = path;
        let mut parent = loop {
            let directory = if path.as_os_str().is_empty() { Path::new(".") } else { path };
            match File::options().read(true).custom_flags(libc::O_DIRECTORY).open(directory) {
                Ok(file) => break file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let Some(name) = path.file_name() else { return Err(e) };
                    missing.push(CString::new(name.as_encoded_bytes())?);
                    path = path.parent().ok_or(e)?;
                }
                Err(e) => return Err(e),
            }
        };
        for name in missing.into_iter().rev() {
            let created = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } == 0;
            if !created {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
            let child = open_at(&parent, &name, libc::O_DIRECTORY)?;
            if created {
                self.0.push((parent, name, child.try_clone()?));
            }
            parent = child;
        }
        Ok(parent)
    }
}

impl Drop for Created {
    fn drop(&mut self) {
        for (parent, name, dir) in self.0.iter().rev() {
            let _ = unlink(parent, name, dir, libc::AT_REMOVEDIR);
        }
    }
}

#[cfg(target_os = "linux")]
fn check_mount(stat: &libc::statfs) -> Result<(), Skip> {
    linux_mount(stat.f_type as libc::c_long)
}

#[cfg(any(test, target_os = "linux"))]
fn linux_mount(kind: libc::c_long) -> Result<(), Skip> {
    const TMPFS: libc::c_long = 0x01021994;
    const OVERLAY: libc::c_long = 0x794c7630;
    const NFS: libc::c_long = 0x6969;
    const SMB: libc::c_long = 0x517b;
    const AFS: libc::c_long = 0x5346414f;
    const CODA: libc::c_long = 0x73757245;
    const NCP: libc::c_long = 0x564c;
    const FUSE: libc::c_long = 0x65735546;
    const LUSTRE: libc::c_long = 0x0bd00bd0;
    const RAMFS: libc::c_long = 0x858458f6;
    const CIFS: libc::c_long = 0xff534d42;
    const SMB2: libc::c_long = 0xfe534d42;
    const CEPH: libc::c_long = 0xc36400;
    const V9FS: libc::c_long = 0x01021997;
    match kind {
        TMPFS | RAMFS => Err(Skip::Memory),
        OVERLAY => Err(Skip::Overlay),
        FUSE | LUSTRE | NFS | SMB | AFS | CODA | NCP | CIFS | SMB2 | CEPH | V9FS => Err(Skip::Network),
        _ => Ok(()),
    }
}

#[cfg(target_os = "macos")]
fn check_mount(stat: &libc::statfs) -> Result<(), Skip> {
    if stat.f_flags & libc::MNT_LOCAL as u32 == 0 {
        Err(Skip::Network)
    } else {
        Ok(())
    }
}

fn check_dir(dir: &File, disk_bytes: u64) -> Result<(), Skip> {
    let mut stat = MaybeUninit::uninit();
    if unsafe { libc::fstatfs(dir.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(Skip::Unwritable);
    }
    let stat = unsafe { stat.assume_init() };
    check_mount(&stat)?;
    check_space(stat.f_bavail.saturating_mul(stat.f_bsize as _), disk_bytes)
}

fn io_error(error: io::Error) -> Skip {
    match error.raw_os_error() {
        Some(libc::ENOSPC | libc::EDQUOT) => Skip::NoSpace,
        _ => Skip::Unwritable,
    }
}

pub(super) fn transfer(file: &File, bytes: &mut [u8], offset: u64, write: bool) -> Result<(), Skip> {
    let mut perform = || {
        if write {
            file.write_all_at(bytes, offset)
        } else {
            file.read_exact_at(bytes, offset)
        }
    };
    let result = perform();
    #[cfg(target_os = "linux")]
    if let Err(error) = &result
        && matches!(error.raw_os_error(), Some(libc::EINVAL | libc::EOPNOTSUPP))
        && unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, 0) } == 0
    {
        return perform().map_err(io_error);
    }
    result.map_err(io_error)
}

pub(super) fn sync(file: &File) -> Result<(), Skip> {
    if unsafe { libc::fsync(file.as_raw_fd()) } != 0 {
        return Err(io_error(io::Error::last_os_error()));
    }
    Ok(())
}

pub(super) fn with_file<T>(dir: &Path, disk_bytes: u64, run: impl FnOnce(&File) -> Result<T, Skip>) -> Result<T, Skip> {
    let mut limit = MaybeUninit::uninit();
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, limit.as_mut_ptr()) } != 0 {
        return Err(Skip::Unwritable);
    }
    if unsafe { limit.assume_init() }.rlim_cur < disk_bytes {
        return Err(Skip::FileLimit);
    }
    let mut created = Created::default();
    let dir = created.directory(dir).map_err(io_error)?;
    check_dir(&dir, disk_bytes)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let name = CString::new(format!("{PREFIX}{stamp}.tmp")).map_err(|_| Skip::Unwritable)?;
    let file = open_at(&dir, &name, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL).map_err(io_error)?;
    unlink(&dir, &name, &file, 0).map_err(io_error)?;
    #[cfg(target_os = "linux")]
    unsafe {
        libc::fcntl(file.as_raw_fd(), libc::F_SETFL, libc::O_DIRECT)
    };
    #[cfg(target_os = "macos")]
    unsafe {
        libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1)
    };

    run(&file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_cache_and_redirected_cache_are_never_cleaned() {
        let root = crate::tests::temp_dir("shared");
        let target = root.join("shared/rokan-bench");
        fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(root.join("shared"), root.join(".cache")).unwrap();
        let path = target.join(".rokan-bench-123.tmp");
        fs::write(&path, "other").unwrap();
        clean(&root.join(".cache/rokan-bench"), unsafe { libc::geteuid() });
        let survived = fs::read_to_string(&path).ok();
        fs::remove_dir_all(root).unwrap();
        assert_eq!(survived.as_deref(), Some("other"));
    }

    #[test]
    fn linux_skips_fuse_sshfs_lustre_and_nfs() {
        for kind in [0x65735546, 0x0bd00bd0, 0x6969] {
            assert_eq!(linux_mount(kind), Err(Skip::Network));
        }
        assert_eq!(linux_mount(0xef53), Ok(()));
    }

    #[test]
    fn replacement_with_the_same_name_is_not_unlinked() {
        let root = crate::tests::temp_dir("replacement");
        let parent = File::open(&root).unwrap();
        let name = c".rokan-bench-1.tmp";
        let original = open_at(&parent, name, libc::O_CREAT | libc::O_EXCL | libc::O_RDWR).unwrap();
        let path = root.join(".rokan-bench-1.tmp");
        fs::rename(&path, root.join("moved")).unwrap();
        fs::write(&path, b"keep").unwrap();
        assert!(unlink(&parent, name, &original, 0).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"keep");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn too_little_space_skips_disk() {
        assert_eq!(check_space(2_097_151, 1 << 20), Err(Skip::NoSpace));
        assert_eq!(check_space(2_097_152, 1 << 20), Ok(()));
    }

    #[test]
    fn stale_bench_file_in_caller_owned_directory_is_removed() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::tests::temp_dir("caller");
        let dir = root.join(".cache/rokan-bench");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let stale = dir.join(".rokan-bench-42.tmp");
        fs::write(&stale, "").unwrap();
        fs::set_permissions(&stale, fs::Permissions::from_mode(0o600)).unwrap();
        let uid = unsafe { libc::geteuid() };
        clean_as(&dir, uid ^ 1, uid ^ 2);
        assert!(stale.exists());
        clean_as(&dir, uid ^ 1, uid);
        assert!(!dir.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clean_removes_only_benchmark_files() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::tests::temp_dir("clean");
        let dir = root.join(".cache/rokan-bench");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let keep = dir.join(".rokan-bench-keep.tmp");
        std::fs::write(&keep, "keep").unwrap();
        std::fs::write(dir.join(".rokan-bench-123.tmp"), "").unwrap();
        fs::set_permissions(dir.join(".rokan-bench-123.tmp"), fs::Permissions::from_mode(0o600)).unwrap();
        clean(&dir, unsafe { libc::geteuid() });
        assert_eq!(std::fs::read_to_string(&keep).unwrap(), "keep");
        std::fs::remove_file(keep).unwrap();
        clean(&dir, unsafe { libc::geteuid() });
        assert!(!dir.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
