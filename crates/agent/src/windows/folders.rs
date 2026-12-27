//! The folders of the agent, which only the system and the administrators may change.
//!
//! Anyone may create a folder in C:\ProgramData, so an existing one is not trusted by its name. It is opened without
//! following a link, and on that one handle it has to be a folder, not a link, that belongs to the system, to the
//! Administrators or to the administrator at work, before its permissions are set. The handle does not share deletion,
//! so nothing takes the folder's place meanwhile. A new folder has its permissions from the start. A removal checks
//! first that what exists of the folders is the agent's (`check`).
//!
//! Setting them leaves what is inside as it is: C:\ProgramData\Rokan also holds ssh.json, which has its own.

use std::fs::File;
use std::io::{self, ErrorKind};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use rokan_collect::agent::{WINDOWS_DATA_SDDL, WINDOWS_PROGRAM_SDDL};
use rokan_winsec::{Descriptor, current_user, owner, wide_path};
use windows_sys::Win32::Security::Authorization::SE_FILE_OBJECT;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;

use super::Layout;
use super::install::Fault;

pub(super) fn programs(layout: &Layout) -> Result<(), Fault> {
    prepare(&layout.programs, WINDOWS_PROGRAM_SDDL)
}

pub(super) fn data(layout: &Layout) -> Result<(), Fault> {
    if let Some(parent) = layout.shared_parent() {
        prepare(parent, WINDOWS_DATA_SDDL)?;
    }
    prepare(&layout.data, WINDOWS_DATA_SDDL)
}

pub(crate) fn private_folder(path: &Path) -> io::Result<()> {
    prepare(path, WINDOWS_DATA_SDDL).map_err(|fault| io::Error::other(fault.word()))
}

pub(super) fn check(layout: &Layout) -> Result<(), Fault> {
    let folders = [Some(&*layout.programs), layout.shared_parent(), Some(&*layout.data)];
    folders.into_iter().flatten().try_for_each(|path| open(path, 0).map(drop))
}

fn prepare(path: &Path, sddl: &str) -> Result<(), Fault> {
    let descriptor = Descriptor::parse(sddl)?;
    if unsafe { CreateDirectoryW(wide_path(path)?.as_ptr(), &descriptor.attributes()) } == 0 {
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::AlreadyExists {
            return Err(error.into());
        }
    }
    let folder = open(path, WRITE_DAC | WRITE_OWNER)?.ok_or(Fault::File)?;
    let what = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION;
    if unsafe { SetKernelObjectSecurity(folder.as_raw_handle(), what, descriptor.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

fn open(path: &Path, access: u32) -> Result<Option<File>, Fault> {
    let opened = File::options()
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL | access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    let folder = match opened {
        Ok(folder) => folder,
        Err(error) => {
            return match error.kind() {
                ErrorKind::NotFound => Ok(None),
                ErrorKind::PermissionDenied => Err(Fault::Foreign),
                _ => Err(error.into()),
            };
        }
    };
    let attributes = folder.metadata()?.file_attributes();
    let owner = owner(&folder, SE_FILE_OBJECT)?;
    if attributes & FILE_ATTRIBUTE_DIRECTORY == 0
        || attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !(owner.is(WinLocalSystemSid) || owner.is(WinBuiltinAdministratorsSid) || owner == current_user()?)
    {
        return Err(Fault::Foreign);
    }
    Ok(Some(folder))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use super::*;

    #[test]
    fn a_folder_that_is_a_link_or_foreign_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let [target, link, foreign, file, own] = ["target", "link", "foreign", "file", "own"].map(|name| root.path().join(name));
        for folder in [&target, &foreign, &own] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(&file, b"").unwrap();
        let run = |program: &str, words: &[&str]| assert!(Command::new(program).args(words).output().unwrap().status.success());
        run("cmd", &["/c", "mklink", "/J", link.to_str().unwrap(), target.to_str().unwrap()]);
        run("icacls", &[foreign.to_str().unwrap(), "/setowner", "*S-1-5-32-545"]);
        for path in [&link, &foreign, &file] {
            assert_eq!(prepare(path, WINDOWS_DATA_SDDL), Err(Fault::Foreign), "{}", path.display());
            assert_eq!(open(path, 0).map(drop), Err(Fault::Foreign), "{}", path.display());
        }
        assert!(open(&root.path().join("missing").join("below"), 0).unwrap().is_none());
        for path in [own, root.path().join("new")] {
            prepare(&path, WINDOWS_DATA_SDDL).unwrap();
            let folder = File::options()
                .access_mode(READ_CONTROL)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(&path)
                .unwrap();
            assert!(owner(&folder, SE_FILE_OBJECT).unwrap().is(WinBuiltinAdministratorsSid));
        }
    }
}
