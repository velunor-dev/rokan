//! Only execute the verified copy in the agent directory. Limit the copy as well as
//! the initial size check because the uploader can still write to its file.
//! Exclusive creation of the staging file also excludes concurrent installations.
//! `source` is also the hardened open of uploaded plugin packages, with their own size limit. It opens without
//! following links, without blocking and without taking a terminal named by the path as the agent's controlling
//! terminal (whose hangup would kill it); the type, owner and size are checked on the opened file.
//! The disk has the staged program before the rename and the new name before the agent stops for its restart, so a
//! power cut leaves a complete program.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use rokan_collect::Upgrade;
use sha2::{Digest, Sha256};

use crate::manage::files::{permissions, sync_parent};

const MAX: u64 = 64 << 20;

pub(crate) fn source(path: &Path, uid: u32, max: u64) -> Result<File, &'static str> {
    if !path.is_absolute() {
        return Err("file");
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|_| "file")?;
    let meta = file.metadata().map_err(|_| "file")?;
    if !meta.is_file() || meta.uid() != uid || meta.len() > max {
        return Err("file");
    }
    Ok(file)
}

fn checksum(path: &Path) -> Result<String, &'static str> {
    let mut file = File::open(path).map_err(|_| "file")?;
    let mut hash = Sha256::new();
    let mut buf = [0; 16384];
    loop {
        let n = file.read(&mut buf).map_err(|_| "file")?;
        if n == 0 {
            return Ok(hex::encode(hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

pub(super) fn replace(program: &Path, uid: u32, body: &[u8]) -> Result<(), &'static str> {
    let upload = Upgrade::decode(body).ok_or("file")?;
    let file = source(Path::new(&upload.path), uid, MAX)?;
    let new = program.with_extension("new");
    if let Ok(meta) = new.symlink_metadata()
        && meta.is_file()
        && meta
            .modified()
            .ok()
            .and_then(|time| time.elapsed().ok())
            .is_some_and(|age| age > std::time::Duration::from_secs(600))
    {
        fs::remove_file(&new).map_err(|_| "file")?;
    }
    let mut copy = File::options().write(true).create_new(true).mode(0o700).open(&new).map_err(|_| "file")?;
    let result = (|| {
        if io::copy(&mut file.take(MAX + 1), &mut copy).map_err(|_| "file")? > MAX {
            return Err("file");
        }
        drop(copy);
        if checksum(&new)? != upload.sha256 {
            return Err("sum");
        }
        let next = crate::exec::version(&new).ok_or("exec")?;
        let current = rokan_collect::version(crate::VERSION).ok_or("exec")?;
        if next < current || (next == current && checksum(program)? == upload.sha256) {
            return Err("older");
        }
        File::open(&new).and_then(|copy| permissions(&copy, 0o755, None)).map_err(|_| "file")?;
        fs::rename(&new, program).and_then(|()| sync_parent(program)).map_err(|_| "file")
    })();
    if result.is_err() {
        let _ = fs::remove_file(new);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn upgrade_reclaims_only_stale_staging_files() {
        use std::time::{Duration, SystemTime};
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("rokan-agent.new");
        let file = dir.path().join("upload");
        fs::write(&file, b"upload").unwrap();
        let body = format!(r#"{{"sha256":"bad","path":"{}"}}"#, file.display());
        for (age, error) in [(599, "file"), (601, "sum")] {
            File::create(&staged)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs(age))
                .unwrap();
            assert_eq!(
                replace(&dir.path().join("rokan-agent"), file.metadata().unwrap().uid(), body.as_bytes()),
                Err(error)
            );
            assert_eq!(staged.exists(), age < 600);
        }
    }

    #[test]
    fn upgrade_does_not_clobber_a_concurrent_install() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("upload");
        let staged = dir.path().join("rokan-agent.new");
        fs::write(&file, b"upload").unwrap();
        fs::write(&staged, b"installation").unwrap();
        let body = format!(r#"{{"sha256":"{}","path":"{}"}}"#, checksum(&file).unwrap(), file.display());
        assert_eq!(
            replace(&dir.path().join("rokan-agent"), file.metadata().unwrap().uid(), body.as_bytes()),
            Err("file")
        );
        assert_eq!(fs::read(staged).unwrap(), b"installation");
    }

    #[test]
    fn upgrade_accepts_the_same_version_only_if_the_bytes_change() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("rokan-agent");
        let file = dir.path().join("upload");
        fs::write(&program, b"other build").unwrap();
        fs::write(&file, format!("#!/bin/sh\necho {}\n", crate::VERSION)).unwrap();
        let uid = file.metadata().unwrap().uid();
        let body = format!(r#"{{"sha256":"{}","path":"{}"}}"#, checksum(&file).unwrap(), file.display());
        assert_eq!(replace(&program, uid, body.as_bytes()), Ok(()));
        assert_eq!(replace(&program, uid, body.as_bytes()), Err("older"));
        fs::write(&file, b"broken").unwrap();
        let body = format!(r#"{{"sha256":"{}","path":"{}"}}"#, checksum(&file).unwrap(), file.display());
        assert_eq!(replace(&program, uid, body.as_bytes()), Err("exec"));
        assert_ne!(fs::read(program).unwrap(), b"broken");
    }

    #[test]
    fn upgrade_reports_a_program_folder_that_cannot_be_synced() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("rokan-agent");
        let file = dir.path().join("upload");
        fs::write(&program, b"other build").unwrap();
        fs::write(&file, format!("#!/bin/sh\necho {}\n", crate::VERSION)).unwrap();
        fs::write(program.with_extension("fail-sync"), "").unwrap();
        let body = format!(r#"{{"sha256":"{}","path":"{}"}}"#, checksum(&file).unwrap(), file.display());
        assert_eq!(replace(&program, file.metadata().unwrap().uid(), body.as_bytes()), Err("file"));
        assert_eq!(fs::read(program).unwrap(), fs::read(file).unwrap());
    }

    #[test]
    fn upgrade_rejects_symlink_and_foreign_owner() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        let link = dir.path().join("link");
        fs::write(&file, b"x").unwrap();
        symlink(&file, &link).unwrap();
        let uid = file.metadata().unwrap().uid();
        assert!(source(&file, uid, MAX).is_ok());
        let relative = Path::new("Cargo.toml");
        assert!(source(relative, relative.metadata().unwrap().uid(), MAX).is_err());
        assert!(source(&link, uid, MAX).is_err());
        assert!(source(&file, uid ^ 1, MAX).is_err());
        assert!(source(dir.path(), uid, MAX).is_err());
        assert!(source(&file, uid, 0).is_err());
        File::create(&file).unwrap().set_len(MAX + 1).unwrap();
        assert!(source(&file, uid, MAX).is_err());
    }
}
