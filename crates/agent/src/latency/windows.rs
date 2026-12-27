use std::io;
use std::path::Path;

pub(super) use crate::windows::private_folder as folder;

pub(super) fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    if path.with_extension("fail-write").exists() {
        return Err(io::ErrorKind::StorageFull.into());
    }
    crate::windows::save(path, content)
}
