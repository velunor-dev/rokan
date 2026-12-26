// Stage on each destination volume. Keep backups until registration succeeds,
// including the shortcut on a potentially redirected Start menu. Busy images
// keep their .old name until the next repair. Never enumerate an install tree.
// New files are on the disk before the old ones go, or a power cut would leave neither.
use anyhow::{Context, Result, ensure};
use lzma_rust2::XzReader;
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempPath};

type File<'a> = (&'a str, &'a [u8], usize);

fn stage(path: &Path, bytes: &[u8]) -> Result<TempPath> {
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    Ok(tmp.into_temp_path())
}

pub fn extract(path: &Path, packed: &[u8], size: usize) -> Result<TempPath> {
    let mut bytes = Vec::with_capacity(size + 1);
    let read = XzReader::new(packed, false).take(size as u64 + 1).read_to_end(&mut bytes);
    read.with_context(|| format!("Invalid payload: {}", path.display()))?;
    ensure!(bytes.len() == size, "Incomplete payload: {}", path.display());
    stage(path, &bytes)
}

#[derive(Default)]
pub struct Changes(Vec<(PathBuf, Option<TempPath>)>);

impl Changes {
    pub fn swap(&mut self, path: &Path, staged: Option<TempPath>, busy_path: Option<PathBuf>) -> Result<()> {
        if path.try_exists()? {
            ensure!(path.is_file(), "Expected file: {}", path.display());
            let backup = if let Some(old) = busy_path
                && fs::OpenOptions::new().write(true).open(path).is_err()
            {
                let mut old = TempPath::try_from_path(old)?;
                old.disable_cleanup(true);
                old
            } else {
                NamedTempFile::new_in(path.parent().unwrap())?.into_temp_path()
            };
            fs::rename(path, &backup)?;
            self.0.push((path.to_owned(), Some(backup)));
            if let Some(file) = staged {
                file.persist(path)?;
            }
        } else if let Some(file) = staged {
            file.persist(path)?;
            self.0.push((path.to_owned(), None));
        }
        Ok(())
    }

    fn rollback(self) -> Result<()> {
        let mut result = Ok(());
        for (path, backup) in self.0.into_iter().rev() {
            let restored = if let Some(mut previous) = backup {
                previous.disable_cleanup(true);
                fs::rename(&previous, &path).with_context(|| format!("Restore {} from {}", path.display(), previous.display()))
            } else {
                fs::remove_file(&path).with_context(|| format!("Remove {}", path.display()))
            };
            result = result.and(restored);
        }
        result
    }
}

pub fn change(dir: &Path, files: &[File<'_>], setup: Option<&[u8]>, finish: impl FnOnce(&mut Changes, u64) -> Result<()>) -> Result<()> {
    if setup.is_some() {
        fs::create_dir_all(dir.join("agents"))?;
    }
    let mut staged = Vec::with_capacity(files.len() + 1);
    let mut total = setup.map_or(0, |bytes| bytes.len() as u64);
    for &(name, packed, size) in files {
        let path = dir.join(name);
        let file = setup.map(|_| extract(&path, packed, size)).transpose()?;
        staged.push((path, file));
        total += size as u64;
    }
    let path = dir.join("setup.exe");
    let installer = setup.map(|bytes| stage(&path, bytes)).transpose()?;
    staged.push((path, installer));

    let mut changes = Changes::default();
    let result = (|| {
        for (path, file) in staged {
            let old = path.with_added_extension("old");
            changes.swap(&old, None, None)?;
            changes.swap(&path, file, setup.map(|_| old))?;
        }
        finish(&mut changes, total)
    })();
    if let Err(error) = result {
        changes.rollback().with_context(|| error.to_string())?;
        return Err(error);
    }
    drop(changes);
    if setup.is_none() {
        for path in [dir.join("agents"), dir.to_owned()] {
            match fs::remove_dir(path) {
                Err(e) if !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => return Err(e.into()),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use lzma_rust2::{XzOptions, XzWriter};

    const NAMES: [&str; 4] = ["rokan-desktop.exe", "rokan.exe", "agents/agent", "setup.exe"];

    pub fn pack(data: &[u8]) -> Vec<u8> {
        let mut writer = XzWriter::new(Vec::new(), XzOptions::with_preset(6)).unwrap();
        writer.write_all(data).unwrap();
        writer.finish().unwrap()
    }

    fn apply(dir: &Path, version: Option<&[u8]>, finish: impl FnOnce(u64) -> Result<()>) -> Result<()> {
        let data = version.unwrap_or_default();
        let packed = pack(data);
        let files = NAMES[..3].iter().map(|&name| (name, packed.as_slice(), data.len())).collect::<Vec<_>>();
        change(dir, &files, version, |_, total| finish(total))
    }

    fn check(dir: &Path, version: &[u8]) -> Result<()> {
        for name in NAMES {
            assert_eq!(fs::read(dir.join(name))?, version, "{name}");
        }
        Ok(())
    }

    #[test]
    fn unrelated_files_survive_install_repair_update_and_uninstall() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        fs::create_dir_all(dir.join("agents/other"))?;
        let unrelated = ["personal.old", "other.exe", "agents/other/data", "agents/custom"];
        for name in unrelated {
            fs::write(dir.join(name), "keep")?;
        }
        for version in [Some(&b"one"[..]), Some(b"one"), Some(b"two"), None] {
            let old = dir.join("rokan.exe.old");
            fs::write(&old, "stale")?;
            apply(dir, version, |_| Ok(()))?;
            assert!(!old.exists());
            for name in unrelated {
                assert_eq!(fs::read(dir.join(name))?, b"keep");
            }
            if let Some(data) = version {
                check(dir, data)?;
            }
        }
        for name in NAMES {
            assert!(!dir.join(name).exists());
        }
        Ok(())
    }

    #[test]
    fn corrupt_late_file_leaves_entire_installation_untouched() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        apply(dir, Some(b"old"), |_| Ok(()))?;
        let packed = pack(b"new");
        let files: &[File<'_>] = &[(NAMES[0], &packed, 3), (NAMES[1], b"broken", 3)];
        assert!(change(dir, files, Some(b"new"), |_, _| panic!()).is_err());
        check(dir, b"old")
    }

    #[test]
    fn late_failure_restores_previous_files_and_setup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        apply(dir, Some(b"old"), |_| Ok(()))?;
        for version in [Some(&b"new"[..]), None] {
            let result = apply(dir, version, |_| anyhow::bail!("registration failed"));
            assert!(result.is_err());
            check(dir, b"old")?;
        }
        Ok(())
    }

    #[test]
    fn failed_move_restores_files_and_backups_before_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        apply(dir, Some(b"old"), |_| Ok(()))?;
        let blocked = dir.join(NAMES[1]);
        fs::remove_file(&blocked)?;
        fs::create_dir(&blocked)?;
        let backup = dir.join(NAMES[0]).with_added_extension("old");
        fs::write(&backup, "backup")?;
        for version in [Some(&b"new"[..]), None] {
            assert!(apply(dir, version, |_| panic!("registration changed")).is_err());
            assert_eq!(fs::read(&backup)?, b"backup");
            assert_eq!(fs::read(dir.join(NAMES[0]))?, b"old");
            assert_eq!(fs::read(dir.join("setup.exe"))?, b"old");
        }
        fs::remove_dir(blocked)?;
        apply(dir, None, |_| Ok(()))?;
        assert!(!dir.exists());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn delete_sharing_denied_midway_rolls_back_then_allows_retry() -> Result<()> {
        use crate::install::UNINSTALL;
        use std::os::windows::fs::OpenOptionsExt;
        crate::tests::windows_tests::fixture(|root, layout| {
            let dir = &layout.dir;
            apply(dir, Some(b"old"), |size| layout.register(root, size))?;
            let entry = root.open(UNINSTALL)?.get_string("UninstallString")?;
            for version in [Some(&b"new"[..]), None] {
                let lock = fs::OpenOptions::new().read(true).share_mode(3).open(dir.join(NAMES[1]))?;
                assert!(apply(dir, version, |_| panic!("registration changed")).is_err());
                check(dir, b"old")?;
                assert_eq!(root.open(UNINSTALL)?.get_string("UninstallString")?, entry);
                drop(lock);
            }
            apply(dir, None, |_| layout.unregister(root))?;
            assert!(root.open(UNINSTALL).is_err());
            assert!(!dir.exists());
            Ok(())
        })
    }
}
