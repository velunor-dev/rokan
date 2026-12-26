//! Create missing directories relative to a pinned parent. NtCreateFile returns the new
//! directory handle atomically, so cleanup can only mark our own empty directories for
//! deletion, even on early return. DELETE_ON_CLOSE removes the exclusive benchmark file
//! when the handle closes, including process exit. No stale file scan is needed.

use super::{BLOCK, PREFIX, Skip, check_space};
use rokan_winsec::{OwnerOnly, current_user, wide_path};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{FILE_CREATE, FILE_DIRECTORY_FILE, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile};
use windows_sys::Win32::Foundation::{
    ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, STATUS_DISK_FULL, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Kernel::OBJ_CASE_INSENSITIVE;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_RAMDISK, DRIVE_REMOTE};

pub fn clean(_: &Path, _: u32) {}

fn io_error(e: io::Error) -> Skip {
    match e.raw_os_error().map(|code| code as u32) {
        Some(ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL) => Skip::NoSpace,
        _ => Skip::Unwritable,
    }
}

#[derive(Default)]
struct Created(Vec<File>);

impl Created {
    fn directory(&mut self, path: &Path, owner: &OwnerOnly, disk_bytes: u64) -> Result<File, Skip> {
        let mut missing = Vec::new();
        let mut dir = path;
        let parent = loop {
            match File::options()
                .access_mode(FILE_TRAVERSE)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(dir)
            {
                Ok(file) => break file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    missing.push(dir.file_name().ok_or(Skip::Unwritable)?);
                    dir = dir.parent().ok_or(Skip::Unwritable)?;
                }
                Err(e) => return Err(io_error(e)),
            }
        };
        check_dir(dir, disk_bytes)?;
        for part in missing.into_iter().rev() {
            let mut buf: Vec<_> = part.encode_wide().collect();
            let len = size_of_val(&buf[..]).try_into().map_err(|_| Skip::Unwritable)?;
            let name = UNICODE_STRING {
                Length: len,
                MaximumLength: len,
                Buffer: buf.as_mut_ptr(),
            };
            let attrs = OBJECT_ATTRIBUTES {
                Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
                RootDirectory: self.0.last().unwrap_or(&parent).as_raw_handle(),
                ObjectName: &name,
                Attributes: OBJ_CASE_INSENSITIVE as u32,
                SecurityDescriptor: owner.attributes().lpSecurityDescriptor,
                SecurityQualityOfService: null(),
            };
            let mut handle = null_mut();
            let mut status = unsafe { std::mem::zeroed() };
            let result = unsafe {
                NtCreateFile(
                    &mut handle,
                    DELETE | FILE_TRAVERSE | SYNCHRONIZE,
                    &attrs,
                    &mut status,
                    null(),
                    FILE_ATTRIBUTE_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    FILE_CREATE,
                    FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
                    null(),
                    0,
                )
            };
            if result < 0 {
                return Err(if result == STATUS_DISK_FULL { Skip::NoSpace } else { Skip::Unwritable });
            }
            self.0.push(unsafe { File::from_raw_handle(handle) });
        }
        Ok(parent)
    }
}

impl Drop for Created {
    fn drop(&mut self) {
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        while let Some(dir) = self.0.pop() {
            unsafe {
                SetFileInformationByHandle(
                    dir.as_raw_handle(),
                    FileDispositionInfo,
                    (&raw const disposition).cast(),
                    size_of_val(&disposition) as u32,
                );
            }
        }
    }
}

fn check_dir(dir: &Path, disk_bytes: u64) -> Result<(), Skip> {
    let path = wide_path(dir).map_err(io_error)?;
    let mut root = vec![0u16; path.len() + 2];
    let mut sector = 0;
    let mut free = 0;
    unsafe {
        if GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) == 0 {
            return Err(Skip::Unwritable);
        }
        match GetDriveTypeW(root.as_ptr()) {
            DRIVE_REMOTE => return Err(Skip::Network),
            DRIVE_RAMDISK => return Err(Skip::Memory),
            _ => {}
        }
        if GetDiskFreeSpaceW(root.as_ptr(), null_mut(), &mut sector, null_mut(), null_mut()) == 0 || sector == 0 || !BLOCK.is_multiple_of(sector as usize) {
            return Err(Skip::Unwritable);
        }
        if GetDiskFreeSpaceExW(path.as_ptr(), &mut free, null_mut(), null_mut()) == 0 {
            return Err(Skip::Unwritable);
        }
    }
    check_space(free, disk_bytes)
}

pub(super) fn with_file<T>(dir: &Path, disk_bytes: u64, run: impl FnOnce(&File) -> Result<T, Skip>) -> Result<T, Skip> {
    let dir = std::path::absolute(dir).map_err(io_error)?;
    let owner = OwnerOnly::new(&current_user().map_err(io_error)?, FILE_ALL_ACCESS).map_err(io_error)?;
    let mut created = Created::default();
    let _parent = created.directory(&dir, &owner, disk_bytes)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let path = wide_path(&dir.join(format!("{PREFIX}{stamp}.tmp"))).map_err(io_error)?;
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE | DELETE,
            0,
            &owner.attributes(),
            CREATE_NEW,
            FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH | FILE_FLAG_DELETE_ON_CLOSE,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io_error(io::Error::last_os_error()));
    }
    let file = unsafe { File::from_raw_handle(handle) };
    run(&file)
}

pub(super) fn transfer(file: &File, bytes: &mut [u8], offset: u64, write: bool) -> Result<(), Skip> {
    let n = if write {
        file.seek_write(bytes, offset)
    } else {
        file.seek_read(bytes, offset)
    }
    .map_err(io_error)?;
    if n != bytes.len() {
        return Err(Skip::Unwritable);
    }
    Ok(())
}

pub(super) fn sync(file: &File) -> Result<(), Skip> {
    file.sync_all().map_err(io_error)
}
