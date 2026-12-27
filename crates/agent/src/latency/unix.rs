use std::io;
use std::path::Path;

use crate::manage::files;

pub(super) fn folder(path: &Path) -> io::Result<()> {
    files::private_dir(path).map_err(|error| io::Error::other(error.word()))
}

pub(super) fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    files::atomic_write(path, content, None)
}
