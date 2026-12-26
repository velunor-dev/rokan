//! Only the kernel identifies the peer. The account lookup supplies its current name,
//! primary group and home. Check the opened users file on every connection so a replacement
//! cannot race the ownership check. An unreadable list grants no additional access.
//! getsockopt and getpeereid write to local values used only on success. getpwuid_r writes
//! into the local record and buffer. Copy its strings before either goes out of scope.
//!
//! In the static Linux program getpwuid_r knows only /etc/passwd, not the accounts a directory service (LDAP, AD) adds
//! through NSS. getent asks those. Its answer must be one whole record of the asked uid. This runs before the caller is
//! known to be allowed, on the thread that accepts, so ask only about a uid in the users file and for a short time.

use std::ffi::{CStr, OsStr};
use std::fs::OpenOptions;
use std::io::Read;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use libc::{gid_t, uid_t};

use crate::exec;

pub enum Role {
    Admin,
}

#[derive(Clone)]
pub struct Caller {
    pub uid: uid_t,
    pub gid: gid_t,
    pub name: String,
    pub home: PathBuf,
}

#[cfg(target_os = "linux")]
pub(crate) fn peer(stream: &UnixStream) -> Option<u32> {
    let mut credentials = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut credentials).cast(),
            &mut length,
        )
    };
    (result == 0 && length as usize == size_of::<libc::ucred>()).then_some(credentials.uid)
}

#[cfg(target_os = "macos")]
pub(crate) fn peer(stream: &UnixStream) -> Option<u32> {
    let (mut uid, mut gid) = (0, 0);
    (unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn peer(_: &UnixStream) -> Option<u32> {
    None
}

fn account(uid: uid_t) -> Option<Caller> {
    let mut buf = vec![0; 1024];
    loop {
        let mut record = MaybeUninit::uninit();
        let mut result = std::ptr::null_mut();
        let status = unsafe { libc::getpwuid_r(uid, record.as_mut_ptr(), buf.as_mut_ptr(), buf.len(), &mut result) };
        if status == libc::ERANGE {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if status != 0 || result.is_null() {
            return None;
        }
        let entry = unsafe { &*result };
        if entry.pw_name.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        let name = unsafe { CStr::from_ptr(entry.pw_name) }.to_str().ok()?.to_owned();
        let home = OsStr::from_bytes(unsafe { CStr::from_ptr(entry.pw_dir) }.to_bytes()).into();
        return Some(Caller {
            uid,
            gid: entry.pw_gid,
            name,
            home,
        });
    }
}

fn passwd(uid: uid_t, record: &[u8]) -> Option<Caller> {
    let record = std::str::from_utf8(record).ok()?.strip_suffix('\n')?;
    let [name, _, id, gid, _, home, _] = record.split(':').collect::<Vec<_>>()[..] else {
        return None;
    };
    if record.contains('\n') || id != uid.to_string() {
        return None;
    }
    Some(Caller {
        uid,
        gid: gid.parse().ok()?,
        name: name.into(),
        home: home.into(),
    })
}

pub fn admit(users: &Path, stream: &UnixStream) -> Option<(Role, Caller)> {
    let uid = peer(stream)?;
    let euid = unsafe { libc::geteuid() };
    let caller = account(uid).or_else(|| {
        let listed = records(users, euid)?
            .split(|&b| b == b'\n')
            .any(|line| line.starts_with(format!("{uid} ").as_bytes()));
        listed.then(|| passwd(uid, &exec::getent(uid)?)).flatten()
    })?;
    authorize(users, caller, euid)
}

fn records(users: &Path, euid: uid_t) -> Option<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(users)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != euid || meta.mode() & 0o022 != 0 {
        return None;
    }
    let mut records = Vec::new();
    file.read_to_end(&mut records).ok()?;
    Some(records)
}

fn authorize(users: &Path, caller: Caller, euid: uid_t) -> Option<(Role, Caller)> {
    if caller.uid != 0 && caller.uid != euid {
        if caller.name.is_empty() || caller.name.contains(char::is_whitespace) {
            return None;
        }
        let expected = format!("{} {} admin", caller.uid, caller.name);
        if !records(users, euid)?.split(|&b| b == b'\n').any(|line| line == expected.as_bytes()) {
            return None;
        }
    }
    Some((Role::Admin, caller))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve;
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::Arc;
    use std::time::Duration;

    fn euid() -> uid_t {
        unsafe { libc::geteuid() }
    }

    fn alice() -> Caller {
        caller(if euid() == 502 { 503 } else { 502 }, "alice")
    }

    fn write_users(path: &Path, contents: &str) {
        fs::write(path, contents).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    }

    fn caller(uid: u32, name: &str) -> Caller {
        Caller {
            uid,
            gid: 20,
            name: name.into(),
            home: Path::new("/home").join(name),
        }
    }

    #[test]
    fn only_one_whole_record_of_the_uid_names_an_account() {
        let named = |record: &str| passwd(20001, record.as_bytes());
        let user = named("ada@corp.example:*:20001:20000:Ada:/home/corp/ada:/bin/bash\n").unwrap();
        assert_eq!(
            (user.uid, user.gid, user.name.as_str(), user.home.as_path()),
            (20001, 20000, "ada@corp.example", Path::new("/home/corp/ada"))
        );
        for record in [
            "",
            "ada:x:20001:20000:Ada:/home/ada:/bin/bash",
            "ada:x:20002:20000:Ada:/home/ada:/bin/bash\n",
            "ada:x:020001:20000:Ada:/home/ada:/bin/bash\n",
            "ada:x:20001::Ada:/home/ada:/bin/bash\n",
            "ada:x:20001:20000:/home/ada:/bin/bash\n",
            "ada:x:20001:20000:A:da:/home/ada:/bin/bash\n",
            "ada:x:20001:20000:Ada:/home/ada:/bin/bash\nbob:x:20001:20000:Bob:/home/bob:/bin/bash\n",
        ] {
            assert!(named(record).is_none(), "{record:?}");
        }
    }

    #[test]
    fn listed_admin_is_admitted() {
        let dir = tempfile::tempdir().unwrap();
        let users = dir.path().join("users");
        let uid = alice().uid;
        write_users(&users, &format!("504 bob admin\n{uid} alice admin\n"));
        let (Role::Admin, user) = authorize(&users, alice(), euid()).unwrap();
        assert_eq!(
            (user.uid, user.gid, user.name.as_str(), user.home.as_path()),
            (uid, 20, "alice", Path::new("/home/alice"))
        );
    }

    #[test]
    fn own_euid_is_always_admitted() {
        let dir = tempfile::tempdir().unwrap();
        let (stream, _peer) = UnixStream::pair().unwrap();
        let (_, caller) = admit(&dir.path().join("missing"), &stream).unwrap();
        assert_eq!(caller.uid, euid());
        assert!(!caller.name.is_empty());
    }

    #[test]
    fn root_is_always_admitted() {
        let dir = tempfile::tempdir().unwrap();
        assert!(authorize(&dir.path().join("missing"), caller(0, "root"), 501).is_some());
    }

    #[test]
    fn reused_uid_with_another_name_is_denied() {
        let dir = tempfile::tempdir().unwrap();
        let users = dir.path().join("users");
        write_users(&users, &format!("{} former admin\n504 alice admin\n", alice().uid));
        assert!(authorize(&users, alice(), euid()).is_none());
    }

    #[test]
    fn unknown_role_is_denied() {
        let dir = tempfile::tempdir().unwrap();
        let users = dir.path().join("users");
        let uid = alice().uid;
        for line in ["alice viewer", "alice", "alice admin extra", " alice admin", "alice admin\r"] {
            write_users(&users, &format!("{uid} {line}\n"));
            assert!(authorize(&users, alice(), euid()).is_none(), "{line:?}");
        }
    }

    #[test]
    fn users_writable_by_others_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let users = dir.path().join("users");
        write_users(&users, &format!("{} alice admin\n", alice().uid));
        for mode in [0o664, 0o646] {
            fs::set_permissions(&users, fs::Permissions::from_mode(mode)).unwrap();
            assert!(authorize(&users, alice(), euid()).is_none());
        }
        fs::set_permissions(&users, fs::Permissions::from_mode(0o644)).unwrap();
        let wrong_owner = if euid() == 0 { 1 } else { 0 };
        assert!(authorize(&users, alice(), wrong_owner).is_none());
        let link = dir.path().join("link");
        symlink(&users, &link).unwrap();
        assert!(authorize(&link, alice(), euid()).is_none());
    }

    fn request(server: &Arc<serve::Server>, frame: &[u8]) -> Vec<u8> {
        let (mut client, socket) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        client.write_all(frame).unwrap();
        if !frame.is_empty() {
            client.shutdown(std::net::Shutdown::Write).unwrap();
        }
        serve::admit_with(server, socket, |users, _| authorize(users, alice(), euid()));
        let mut reply = Vec::new();
        if let Err(error) = client.read_to_end(&mut reply) {
            assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
        }
        reply
    }

    #[test]
    fn unlisted_uid_is_denied() {
        let (_dir, _, server) = serve::tests::setup(crate::LIMITS, Vec::new);
        for frame in ["agent.status 0\n", "monitor.reading 0\n", "invalid\n", ""] {
            assert_eq!(request(&server, frame.as_bytes()), b"error denied\n");
        }
    }

    #[test]
    fn users_edit_applies_to_next_connection() {
        let (dir, _, server) = serve::tests::setup(crate::LIMITS, Vec::new);
        let users = dir.path().join("users");
        let status = b"agent.status 0\n";
        assert_eq!(request(&server, status), b"error denied\n");
        write_users(&users, &format!("{} alice admin\n", alice().uid));
        assert!(request(&server, status).starts_with(b"ok "));
        fs::write(&users, "").unwrap();
        assert_eq!(request(&server, status), b"error denied\n");
    }
}
