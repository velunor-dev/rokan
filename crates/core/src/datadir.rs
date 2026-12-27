//! Guard the private data directory with an exclusive lock for DataDir's lifetime.
//! Enforce 0700 on Unix. Limit Windows access to the current user and let children inherit.
//!
//! Explicitly unlock before closing: flock belongs to the open file description.
//! A concurrent spawn can keep a descriptor until exec even with close-on-exec,
//! preventing an immediate reopen.
//!
//! The pre_exec test closure is safe because it only closes, reads and writes
//! inherited descriptors (async-signal-safe, no allocation or locks). Close the
//! child's copy of the release pipe writer so parent cleanup always delivers EOF.

use std::fmt;
use std::fs::{self, File, TryLockError};
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const DB_FILE: &str = "rokan.sqlite";
pub const INIT_TMP: &str = "rokan.init.sqlite";
pub const RESET_TMP: &str = "rokan.reset.sqlite";
pub const ROOT_TMP: &str = "rokan.root.sqlite";
pub const SETTINGS_FILE: &str = "settings.json";

const LOCK_FILE: &str = "rokan.lock";

#[derive(Clone, Copy)]
pub enum TempDb {
    Init,
    Reset,
    Root,
}

impl TempDb {
    pub fn file_name(self) -> &'static str {
        match self {
            TempDb::Init => INIT_TMP,
            TempDb::Reset => RESET_TMP,
            TempDb::Root => ROOT_TMP,
        }
    }
}

#[derive(Debug)]
pub struct DataDir {
    path: PathBuf,
    lock: File,
}

impl Drop for DataDir {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

impl DataDir {
    pub fn open(path: &Path) -> Result<DataDir, DataDirError> {
        fs::create_dir_all(path)?;
        #[cfg(windows)]
        rokan_winsec::protect_path(path)?;
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        let lock = File::options().create(true).write(true).truncate(false).open(path.join(LOCK_FILE))?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => DataDirError::Locked,
            TryLockError::Error(e) => DataDirError::Io(e),
        })?;
        Ok(DataDir {
            path: path.to_path_buf(),
            lock,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Debug)]
pub enum DataDirError {
    Locked,
    Io(io::Error),
}

impl From<io::Error> for DataDirError {
    fn from(e: io::Error) -> Self {
        DataDirError::Io(e)
    }
}

impl fmt::Display for DataDirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataDirError::Locked => f.write_str("data directory is in use by another process"),
            DataDirError::Io(e) => write!(f, "data directory I/O error: {e}"),
        }
    }
}

impl std::error::Error for DataDirError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DataDirError::Locked => None,
            DataDirError::Io(e) => Some(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_open_is_locked() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("data");
        let first = DataDir::open(&path).unwrap();
        assert!(matches!(DataDir::open(&path), Err(DataDirError::Locked)));
        drop(first);
        DataDir::open(&path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_child_between_fork_and_exec_does_not_keep_the_lock() {
        use std::io::{Read, Write};
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        use std::process::Command;
        use std::sync::mpsc;
        use std::time::Duration;

        const DEADLINE: Duration = Duration::from_secs(10);
        let tmp = tempfile::tempdir().unwrap();
        let first = DataDir::open(tmp.path()).unwrap();
        let (mut forked, mut tell) = std::io::pipe().unwrap();
        let (mut wait, mut release) = std::io::pipe().unwrap();
        let release_in_child = release.as_raw_fd();
        let mut command = Command::new("/usr/bin/true");
        unsafe {
            command.pre_exec(move || {
                drop(OwnedFd::from_raw_fd(release_in_child));
                tell.write_all(&[0])?;
                wait.read_exact(&mut [0])
            });
        }
        let (ready_tx, ready) = mpsc::channel();
        std::thread::spawn(move || ready_tx.send(forked.read_exact(&mut [0])));
        let (done_tx, done) = mpsc::channel();
        std::thread::spawn(move || done_tx.send(command.status()));
        ready
            .recv_timeout(DEADLINE)
            .expect("waiting for the child to reach pre_exec timed out")
            .expect("the child did not report from pre_exec");
        drop(first);
        let reopened = DataDir::open(tmp.path());
        release.write_all(&[0]).unwrap();
        let status = done.recv_timeout(DEADLINE).expect("waiting for the spawning thread to end timed out");
        assert!(status.unwrap().success());
        reopened.unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn open_sets_mode_700() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::open(tmp.path()).unwrap();
        let mode = fs::metadata(dir.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
