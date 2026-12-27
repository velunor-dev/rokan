//! Replaces a remote file at once: the new content goes to a temporary file next to it, which is
//! published by a rename only after it is synced, where the server can, and closed. Without an
//! answer to the rename, the target may be either file.
//! It goes where a link points and replaces only regular files. They keep their permissions, and
//! their owner and group where the server allows it. A new file gets 0644 less the umask of the
//! server. Windows has none of these.
//! Dropping the future schedules best-effort cleanup on the same session.
//! shortcut: a write cut off by quitting Rokan or by a lost connection leaves its .rokan-* file on
//! the server, remove those of earlier runs if they pile up.
//! With `expect`, a target that is gone or a link that leads elsewhere by the end is a conflict too.
//! The limits of `expect` and of replacing by rename are those of an upload, see transfer.rs.

use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use rokan_ssh::sftp::{Kind, Metadata, Sftp, SftpError};
use tokio::io::AsyncRead;

use super::path::windows_writable;
use super::transfer::{FileError, copy_error, destination, publish, settle, split_remote, unexpected};
use crate::vault::open::random_uuid;

struct Temporary {
    sftp: Arc<Sftp>,
    path: String,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.path.is_empty() {
            let sftp = self.sftp.clone();
            let path = std::mem::take(&mut self.path);
            tokio::spawn(async move {
                let _ = sftp.remove(&path).await;
            });
        }
    }
}

pub async fn replace_file(
    sftp: &Arc<Sftp>,
    path: &str,
    windows: bool,
    content: &mut (impl AsyncRead + Unpin),
    expect: Option<(u64, u64)>,
    moved: &AtomicU64,
    renaming: &mut bool,
) -> Result<u64, FileError> {
    if windows && !windows_writable(path) {
        return Err(FileError::Invalid("remote"));
    }
    let (parent, name) = split_remote(path).ok_or(FileError::Invalid("remote"))?;
    let changed = |found: &Option<Metadata>| expect.is_some() && found.as_ref().is_none_or(|found| unexpected(expect, found));
    let (path, existing) = destination(sftp, parent, name).await?;
    if existing.as_ref().is_some_and(|found| found.kind != Kind::File) {
        return Err(FileError::NotAFile);
    }
    if changed(&existing) {
        return Err(FileError::Exists);
    }
    let replaced = existing.filter(|_| !windows);
    let private = windows || replaced.is_some();
    let mode = if windows {
        0o600
    } else {
        replaced.as_ref().and_then(|found| found.mode).unwrap_or(0o644) & 0o777
    };
    let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
    let temp = format!("{dir}.rokan-{}", random_uuid().map_err(|_| FileError::Local(io::ErrorKind::Other))?);
    let file = sftp.create(&temp, if private { 0o600 } else { 0o644 }).await?;
    let mut tmp = Temporary {
        sftp: sftp.clone(),
        path: temp,
    };
    let write = async {
        let size = sftp.upload(&file, 0, content, moved).await.map_err(copy_error)?;
        settle(sftp, &file, replaced.as_ref(), false, mode).await?;
        Ok::<_, FileError>(size)
    }
    .await;
    let close = sftp.close(file).await;
    let result = async {
        let size = write?;
        close?;
        if expect.is_some() {
            let (now, found) = destination(sftp, parent, name).await?;
            if now != path || changed(&found) {
                return Err(FileError::Exists);
            }
        }
        *renaming = true;
        publish(sftp, &tmp.path, &path, true).await.map_err(|error| match error {
            FileError::Remote(SftpError::Closed | SftpError::Timeout) => FileError::Unconfirmed,
            error => error,
        })?;
        Ok(size)
    }
    .await;
    if result.is_err() {
        let _ = sftp.remove(&tmp.path).await;
    }
    tmp.path.clear();
    result
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    use rokan_ssh_testkit::{SftpConfig, regroup};

    use super::*;
    use crate::ssh::Mode;
    use crate::ssh::forward::tests::{pattern, until};
    use crate::ssh::sftp::tests::served;
    use crate::ssh::transfer::tests::version;
    use crate::testing::Fixture;

    struct Remote {
        env: Fixture,
        root: tempfile::TempDir,
        base: String,
    }

    async fn remote() -> Remote {
        let (env, root, base) = served(SftpConfig::new).await;
        Remote { env, root, base }
    }

    impl Remote {
        async fn replace(&self, name: &str, mut content: &[u8], expect: Option<(u64, u64)>) -> (Result<u64, FileError>, u64, bool) {
            let sftp = self.env.manager.sftp(self.env.id, Mode::Interactive).await.unwrap();
            let (moved, mut renaming) = (AtomicU64::new(0), false);
            let path = format!("{}/{name}", self.base);
            let result = replace_file(&sftp, &path, false, &mut content, expect, &moved, &mut renaming).await;
            (result, moved.into_inner(), renaming)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.path().join(name)
        }

        fn names(&self) -> Vec<String> {
            let entries = std::fs::read_dir(self.root.path()).unwrap();
            let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_replaced_file_keeps_its_mode_and_owner() {
        let remote = remote().await;
        let file = remote.path("a");
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o640)).unwrap();
        let group = regroup(&file);
        std::os::unix::fs::symlink("a", remote.path("link")).unwrap();
        let data = pattern(100_000);
        let (result, moved, renaming) = remote.replace("link", &data, Some(version(&file))).await;
        assert_eq!((result.unwrap(), moved, renaming), (100_000, 100_000, true));
        let meta = std::fs::metadata(&file).unwrap();
        assert!(std::fs::read(&file).unwrap() == data);
        assert_eq!(meta.mode() & 0o777, 0o640);
        assert_eq!(meta.gid(), group);
        assert_eq!(remote.names(), ["a", "link"]);
        assert!(std::fs::symlink_metadata(remote.path("link")).unwrap().is_symlink());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_changed_is_left_alone() {
        let remote = remote().await;
        let (size, modified) = version(&remote.path("a"));
        for expect in [(size + 1, modified), (size, modified + 1)] {
            let (result, moved, renaming) = remote.replace("a", b"new", Some(expect)).await;
            assert!(matches!(result, Err(FileError::Exists)), "{result:?}");
            assert_eq!((moved, renaming), (0, false));
        }
        assert_eq!(remote.names(), ["a"]);

        let gate = remote.env.server.sftp().hold_after(remote.env.server.sftp().moved());
        let change = async {
            until(|| remote.names().len() == 2, "no temporary file").await;
            std::fs::write(remote.path("a"), b"changed meanwhile").unwrap();
            gate.send_replace(true);
        };
        let ((result, _, renaming), ()) = tokio::join!(remote.replace("a", b"new", Some((size, modified))), change);
        assert!(matches!(result, Err(FileError::Exists)), "{result:?}");
        assert!(!renaming);
        assert_eq!(std::fs::read(remote.path("a")).unwrap(), b"changed meanwhile");
        assert_eq!(remote.names(), ["a"]);

        remote.replace("a", b"new", None).await.0.unwrap();
        assert_eq!(std::fs::read(remote.path("a")).unwrap(), b"new");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_went_away_or_a_link_that_moved_is_a_conflict() {
        let remote = remote().await;
        let (file, link) = (remote.path("a"), remote.path("link"));
        let expect = version(&file);
        for moved in [false, true] {
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink("a", &link).unwrap();
            let gate = remote.env.server.sftp().hold_after(remote.env.server.sftp().moved());
            let change = async {
                until(|| remote.names().iter().any(|name| name.starts_with(".rokan-")), "no temporary file").await;
                std::fs::remove_file(if moved { &link } else { &file }).unwrap();
                if moved {
                    std::os::unix::fs::symlink("b", &link).unwrap();
                }
                gate.send_replace(true);
            };
            if moved {
                std::fs::write(&file, b"rokan").unwrap();
                std::fs::write(remote.path("b"), b"other").unwrap();
                for name in ["a", "b"] {
                    let same = std::fs::File::options().write(true).open(remote.path(name)).unwrap();
                    same.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(expect.1)).unwrap();
                }
            }
            let ((result, _, renaming), ()) = tokio::join!(remote.replace("link", b"new", Some(expect)), change);
            assert!(matches!(result, Err(FileError::Exists)), "{result:?}");
            assert!(!renaming);
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"rokan");
        assert_eq!(remote.names(), ["a", "b", "link"]);

        let (result, moved, _) = remote.replace("gone", b"new", Some(expect)).await;
        assert!(matches!(result, Err(FileError::Exists)), "{result:?}");
        assert_eq!((moved, remote.path("gone").exists()), (0, false));
        remote.replace("gone", b"new", None).await.0.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_lost_rename_is_unconfirmed_and_a_refused_one_is_not() {
        for done in [false, true] {
            let remote = remote().await;
            remote.env.server.sftp().hang_up("posix-rename", 1, done);
            let (result, _, renaming) = remote.replace("a", b"new", None).await;
            assert!(matches!(result, Err(FileError::Unconfirmed)), "{result:?}");
            assert!(renaming);
            assert_eq!(std::fs::read(remote.path("a")).unwrap(), if done { b"new".as_slice() } else { b"rokan" });
        }
        let remote = remote().await;
        remote.env.server.sftp().fail("posix-rename", 1);
        let (result, ..) = remote.replace("a", b"new", None).await;
        assert!(matches!(result, Err(FileError::Remote(SftpError::Failure(_)))), "{result:?}");
        assert_eq!(remote.names(), ["a"]);
    }
}
