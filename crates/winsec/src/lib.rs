//! Keep the ACL, owner SID and descriptor at stable addresses. SECURITY_ATTRIBUTES
//! borrows the descriptor and must only be used while its OwnerOnly or Descriptor is alive.

pub mod user_path;

#[cfg(windows)]
pub use windows::*;

pub fn verbatim(wide: &[u16]) -> Vec<u16> {
    const SLASH: u16 = b'/' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    const QUESTION: u16 = b'?' as u16;
    const COLON: u16 = b':' as u16;
    let separator = |c| matches!(c, SLASH | BACKSLASH);
    let (prefix, tail) = match wide {
        [BACKSLASH, BACKSLASH, QUESTION, BACKSLASH, ..] => return wide.to_vec(),
        [a, b, rest @ ..] if separator(*a) && separator(*b) => (r"\\?\UNC\", rest),
        [drive, COLON, slash, ..] if u8::try_from(*drive).is_ok_and(|c| c.is_ascii_alphabetic()) && separator(*slash) => (r"\\?\", wide),
        _ => return wide.to_vec(),
    };
    prefix
        .encode_utf16()
        .chain(tail.iter().map(|&c| if c == SLASH { BACKSLASH } else { c }))
        .collect()
}

#[cfg(windows)]
mod windows {
    use std::ffi::CStr;
    use std::io;
    use std::mem::size_of_val;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, absolute};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidA, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        SE_KERNEL_OBJECT, SE_OBJECT_TYPE, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::*;
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, SECURITY_DESCRIPTOR_REVISION};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    pub fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
        let wide: Vec<_> = absolute(path)?.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut path = super::verbatim(&wide);
        path.push(0);
        Ok(path)
    }

    #[derive(Clone, PartialEq, Eq, Hash)]
    pub struct Sid(Vec<u8>);

    impl Sid {
        pub fn as_psid(&self) -> PSID {
            self.0.as_ptr().cast_mut().cast()
        }

        pub fn is(&self, account: WELL_KNOWN_SID_TYPE) -> bool {
            unsafe { IsWellKnownSid(self.as_psid(), account) != 0 }
        }

        pub fn to_string_sid(&self) -> io::Result<String> {
            let mut value = null_mut();
            unsafe {
                if ConvertSidToStringSidA(self.as_psid(), &mut value) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let sid = CStr::from_ptr(value.cast()).to_string_lossy().into_owned();
                LocalFree(value.cast());
                Ok(sid)
            }
        }
    }

    pub fn current_user() -> io::Result<Sid> {
        token_user(unsafe { GetCurrentProcess() })
    }

    pub fn process_user(pid: u32) -> io::Result<Sid> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        process_sid(&process)
    }

    pub fn process_sid(process: &OwnedHandle) -> io::Result<Sid> {
        token_user(process.as_raw_handle())
    }

    fn token_user(process: HANDLE) -> io::Result<Sid> {
        let mut token = null_mut();
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        token_sid(&unsafe { OwnedHandle::from_raw_handle(token) })
    }

    pub fn token_sid(token: &OwnedHandle) -> io::Result<Sid> {
        let mut user = [0usize; (size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<usize>())];
        let mut len = 0;
        unsafe {
            if GetTokenInformation(token.as_raw_handle(), TokenUser, user.as_mut_ptr().cast(), size_of_val(&user) as u32, &mut len) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(copy_sid((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid))
        }
    }

    /// The owner of a file, folder or pipe, whose handle needs READ_CONTROL.
    pub fn owner(object: &impl AsRawHandle, kind: SE_OBJECT_TYPE) -> io::Result<Sid> {
        let (mut owner, mut descriptor) = (null_mut(), null_mut());
        unsafe {
            let status = GetSecurityInfo(
                object.as_raw_handle(),
                kind,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let sid = copy_sid(owner);
            LocalFree(descriptor);
            Ok(sid)
        }
    }

    unsafe fn copy_sid(sid: PSID) -> Sid {
        unsafe { Sid(std::slice::from_raw_parts(sid.cast(), GetLengthSid(sid) as usize).to_vec()) }
    }

    pub struct Descriptor(PSECURITY_DESCRIPTOR);

    impl Descriptor {
        pub fn parse(sddl: &str) -> io::Result<Self> {
            let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
            let mut descriptor = null_mut();
            if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(descriptor))
        }

        pub fn as_ptr(&self) -> PSECURITY_DESCRIPTOR {
            self.0
        }

        pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: self.0,
                bInheritHandle: 0,
            }
        }
    }

    impl Drop for Descriptor {
        fn drop(&mut self) {
            unsafe { LocalFree(self.0) };
        }
    }

    const ACL_WORDS: usize = (size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize).div_ceil(4);

    fn allow(sid: &Sid, access: u32, flags: ACE_FLAGS) -> io::Result<Box<[u32; ACL_WORDS]>> {
        let mut buffer = Box::new([0u32; ACL_WORDS]);
        let acl = buffer.as_mut_ptr().cast();
        unsafe {
            if InitializeAcl(acl, size_of_val(&*buffer) as u32, ACL_REVISION) == 0
                || AddAccessAllowedAceEx(acl, ACL_REVISION, flags, access, sid.as_psid()) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(buffer)
    }

    pub struct OwnerOnly {
        _owner: Sid,
        _acl: Box<[u32; ACL_WORDS]>,
        descriptor: Box<SECURITY_DESCRIPTOR>,
    }

    impl OwnerOnly {
        pub fn new(sid: &Sid, access: u32) -> io::Result<Self> {
            let owner = sid.clone();
            let acl = allow(sid, access, 0)?;
            let mut descriptor: Box<SECURITY_DESCRIPTOR> = Box::new(unsafe { std::mem::zeroed() });
            let sd = (&raw mut *descriptor).cast();
            unsafe {
                if InitializeSecurityDescriptor(sd, SECURITY_DESCRIPTOR_REVISION) == 0
                    || SetSecurityDescriptorOwner(sd, owner.as_psid(), 0) == 0
                    || SetSecurityDescriptorDacl(sd, 1, acl.as_ptr().cast(), 0) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(Self {
                _owner: owner,
                _acl: acl,
                descriptor,
            })
        }

        pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: (&raw const *self.descriptor).cast_mut().cast(),
                bInheritHandle: 0,
            }
        }
    }

    pub fn protect_path(path: &Path) -> io::Result<()> {
        let flags = if path.metadata()?.is_dir() {
            OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
        } else {
            0
        };
        let acl = allow(&current_user()?, FILE_ALL_ACCESS, flags)?;
        let path = wide_path(path)?;
        let status = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                acl.as_ptr().cast(),
                null(),
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        Ok(())
    }

    pub fn owner_only_dacl(path: &Path) -> io::Result<bool> {
        let path = wide_path(path)?;
        check_dacl(true, |acl, descriptor| unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                acl,
                null_mut(),
                descriptor,
            )
        })
    }

    pub fn owner_only_pipe(pipe: &std::fs::File) -> io::Result<bool> {
        check_dacl(false, |acl, descriptor| unsafe {
            GetSecurityInfo(
                pipe.as_raw_handle(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                acl,
                null_mut(),
                descriptor,
            )
        })
    }

    fn check_dacl(protected: bool, read: impl FnOnce(*mut *mut ACL, *mut PSECURITY_DESCRIPTOR) -> u32) -> io::Result<bool> {
        let user = current_user()?;
        let (mut acl, mut descriptor) = (null_mut(), null_mut());
        let status = read(&mut acl, &mut descriptor);
        unsafe {
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let (mut control, mut revision, mut ace) = (0, 0, null_mut());
            let result = if GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0 {
                Err(io::Error::last_os_error())
            } else if (protected && control & SE_DACL_PROTECTED == 0) || acl.is_null() || (*acl).AceCount != 1 {
                Ok(false)
            } else if GetAce(acl, 0, &mut ace) == 0 {
                Err(io::Error::last_os_error())
            } else {
                let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
                Ok(u32::from((*ace).Header.AceType) == ACCESS_ALLOWED_ACE_TYPE && EqualSid((&raw mut (*ace).SidStart).cast(), user.as_psid()) != 0)
            };
            LocalFree(descriptor);
            result
        }
    }
}

#[test]
fn long_paths_get_verbatim_prefix() {
    for (input, expected) in [
        (r"C:\a", r"\\?\C:\a"),
        ("C:/a/b", r"\\?\C:\a\b"),
        (r"\\srv\share\a", r"\\?\UNC\srv\share\a"),
        (r"\\?\C:\a", r"\\?\C:\a"),
        (r"a\b", r"a\b"),
        (r"C:\Users\张 三", r"\\?\C:\Users\张 三"),
    ] {
        assert_eq!(verbatim(&input.encode_utf16().collect::<Vec<_>>()), expected.encode_utf16().collect::<Vec<_>>());
    }
}
