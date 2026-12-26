//! Bounded import reads. On Unix use nonblocking opens to avoid hanging on FIFOs. Allow dotfile
//! symlinks for SSH config and keys but refuse them for FinalShell files. Check the open handle
//! and bound the read independently since files can grow. Grow into fresh wiped storage so
//! reallocation cannot leave secret bytes behind.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

use zeroize::Zeroizing;

use crate::ImportError;

pub fn read(path: &Path, limit: u64, follow_symlinks: bool) -> Result<Zeroizing<Vec<u8>>, ImportError> {
    read_with_metadata(path, limit, follow_symlinks).map(|(bytes, _)| bytes)
}

pub fn read_with_metadata(path: &Path, limit: u64, follow_symlinks: bool) -> Result<(Zeroizing<Vec<u8>>, std::fs::Metadata), ImportError> {
    let unreadable = || ImportError::Unreadable(path.to_owned());
    let file = open(path, follow_symlinks).map_err(|error| match error.kind() {
        ErrorKind::NotFound => ImportError::NotFound(path.to_owned()),
        _ => unreadable(),
    })?;
    let meta = file.metadata().map_err(|_| unreadable())?;
    #[cfg(windows)]
    if !follow_symlinks && is_reparse_point(&meta) {
        return Err(unreadable());
    }
    if !meta.is_file() {
        return Err(unreadable());
    }
    if meta.len() > limit {
        return Err(ImportError::TooLarge(path.to_owned()));
    }
    match bounded(file, meta.len(), limit) {
        Ok(Some(buf)) => Ok((buf, meta)),
        Ok(None) => Err(ImportError::TooLarge(path.to_owned())),
        Err(_) => Err(unreadable()),
    }
}

fn bounded(reader: impl Read, len: u64, limit: u64) -> std::io::Result<Option<Zeroizing<Vec<u8>>>> {
    let cap = usize::try_from(limit + 1).map_err(|_| ErrorKind::OutOfMemory)?;
    let mut reader = reader.take(limit + 1);
    let mut buf = Zeroizing::new(vec![0; usize::try_from(len.min(limit) + 1).map_err(|_| ErrorKind::OutOfMemory)?]);
    let mut filled = 0;
    loop {
        if filled == buf.len() {
            if filled == cap {
                return Ok(None);
            }
            let mut larger = Zeroizing::new(vec![0; (filled * 2).min(cap)]);
            larger[..filled].copy_from_slice(&buf[..filled]);
            buf = larger;
        }
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    buf.truncate(filled);
    Ok(Some(buf))
}

#[cfg(unix)]
fn open(path: &Path, follow_symlinks: bool) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    let nofollow = if follow_symlinks { 0 } else { libc::O_NOFOLLOW };
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | nofollow).open(path)
}

#[cfg(windows)]
pub(crate) fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(windows)]
fn open(path: &Path, follow_symlinks: bool) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    let flags = if follow_symlinks { 0 } else { FILE_FLAG_OPEN_REPARSE_POINT };
    std::fs::OpenOptions::new().read(true).custom_flags(flags).open(path)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::process::Command;

    use super::*;

    #[test]
    fn reads_within_limit_and_rejects_larger() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        fs::write(&path, "12345").unwrap();
        assert_eq!(read(&path, 5, false).unwrap().as_slice(), b"12345");
        assert_eq!(read(&path, 4, false), Err(ImportError::TooLarge(path.clone())));
        assert_eq!(
            read(&dir.path().join("missing"), 5, false),
            Err(ImportError::NotFound(dir.path().join("missing")))
        );
    }

    #[test]
    fn content_longer_than_open_length_is_read_up_to_limit() {
        let read = |content: &[u8], len, limit| bounded(content, len, limit).unwrap().map(|buf| buf.to_vec());
        assert_eq!(read(b"123456", 1, 6), Some(b"123456".to_vec()));
        assert_eq!(read(b"123456", 0, 100), Some(b"123456".to_vec()));
        assert_eq!(read(b"1234567", 1, 6), None);
        assert_eq!(read(b"", 0, 6), Some(Vec::new()));
    }

    #[test]
    fn symlinks_follow_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        fs::write(&target, "x").unwrap();
        symlink(&target, &link).unwrap();
        assert_eq!(read(&link, 5, true).unwrap().as_slice(), b"x");
        assert_eq!(read(&link, 5, false), Err(ImportError::Unreadable(link.clone())));
    }

    #[test]
    fn non_regular_files_are_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("fifo");
        assert!(Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        assert_eq!(read(&fifo, 5, true), Err(ImportError::Unreadable(fifo.clone())));
        assert_eq!(read(dir.path(), 5, true), Err(ImportError::Unreadable(dir.path().to_owned())));
    }
}
