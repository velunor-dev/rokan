//! The item as a 0600 file, for computers without a system key service.
//! Only a password slot may reach the disk: anything but the exact encoding of a list with one password slot is
//! refused before the file is touched, so no caller can write the root in the clear, not even in an extra field.
//! The data-directory lock keeps other processes away. An interrupted write leaves at most the temporary file.

use super::{KeyStore, KeyStoreError, PoisonError, REPLACE};
use crate::local_fs::{rename_durable, sync_dir};
use crate::vault::slots::{Slot, SlotList};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub struct FileKeyStore {
    path: PathBuf,
}

impl FileKeyStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn write(&self, expected: Option<&[u8]>, bytes: &[u8]) -> Result<(), KeyStoreError> {
        let sealed =
            SlotList::decode(bytes).is_ok_and(|list| matches!(list.slots[..], [Slot::Password(_)]) && list.encode().is_ok_and(|encoded| *encoded == bytes));
        if !sealed {
            return Err(KeyStoreError::Rejected("only a password slot can be kept in a file".into()));
        }
        let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
        let current = self.load()?.map(Zeroizing::new);
        if current.as_deref().map(Vec::as_slice) != expected {
            return Err(if expected.is_some() { KeyStoreError::Changed } else { KeyStoreError::Exists });
        }
        self.install(bytes).map_err(unavailable)
    }

    fn install(&self, bytes: &[u8]) -> io::Result<()> {
        let tmp = self.path.with_extension("tmp");
        remove(&tmp)?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        rename_durable(&tmp, &self.path)?;
        self.sync()
    }

    fn sync(&self) -> io::Result<()> {
        self.path.parent().map_or(Ok(()), sync_dir)
    }
}

impl KeyStore for FileKeyStore {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        let read = || -> io::Result<Vec<u8>> {
            let mut file = File::open(&self.path)?;
            #[cfg(unix)]
            if file.metadata()?.permissions().mode() & 0o077 != 0 {
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        match read() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(unavailable(e)),
        }
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.write(None, bytes)
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.write(Some(expected), bytes)
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        let _serial = REPLACE.lock().unwrap_or_else(PoisonError::into_inner);
        remove(&self.path).and_then(|()| self.sync()).map_err(unavailable)
    }

    fn password_only(&self) -> bool {
        true
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn unavailable(e: io::Error) -> KeyStoreError {
    KeyStoreError::Unavailable(format!("key file: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::tests::{follows_the_contract, sealed};
    use crate::vault::kdf::RootKey;
    use uuid::Uuid;

    fn store() -> (tempfile::TempDir, FileKeyStore) {
        let tmp = tempfile::tempdir().unwrap();
        let store = FileKeyStore::new(tmp.path().join("vault-slots.json"));
        (tmp, store)
    }

    #[test]
    fn file_store_refuses_a_plain_root() {
        let plain = SlotList::new_direct(Uuid::from_u128(1), RootKey::from_bytes([1; 32])).encode().unwrap();
        let sealed_text = String::from_utf8(sealed(b"pw")).unwrap();
        let smuggled = sealed_text.replace(r#"{"type":"password","#, &format!(r#"{{"type":"password","root":"{}","#, "01".repeat(32)));
        assert!(smuggled != sealed_text && SlotList::decode(smuggled.as_bytes()).is_ok());
        let list = |count| {
            let mut list = SlotList::decode(sealed_text.as_bytes()).unwrap();
            list.slots = (0..count).flat_map(|_| SlotList::decode(sealed_text.as_bytes()).unwrap().slots).collect();
            list.encode().unwrap()
        };
        let (none, two) = (list(0), list(2));
        for bytes in [plain.as_slice(), smuggled.as_bytes(), &none, &two, b"not a slot list", b""] {
            let (tmp, store) = store();
            assert!(matches!(store.create(bytes), Err(KeyStoreError::Rejected(_))));
            assert!(matches!(store.replace(b"", bytes), Err(KeyStoreError::Rejected(_))));
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);

            let kept = sealed(b"pw");
            store.create(&kept).unwrap();
            assert!(matches!(store.create(bytes), Err(KeyStoreError::Rejected(_))));
            assert!(matches!(store.replace(&kept, bytes), Err(KeyStoreError::Rejected(_))));
            assert_eq!(fs::read(&store.path).unwrap(), kept);
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn file_store_follows_the_keystore_contract() {
        let (_tmp, store) = store();
        assert!(store.password_only());
        follows_the_contract(&store);
    }

    #[cfg(unix)]
    #[test]
    fn file_store_keeps_the_file_private() {
        let (_tmp, store) = store();
        let mode = || fs::metadata(&store.path).unwrap().permissions().mode() & 0o777;
        fs::write(store.path.with_extension("tmp"), b"torn").unwrap();
        store.create(&sealed(b"a")).unwrap();
        assert_eq!(mode(), 0o600);
        fs::set_permissions(&store.path, fs::Permissions::from_mode(0o644)).unwrap();
        let read = store.load().unwrap().unwrap();
        assert_eq!(mode(), 0o600);
        store.replace(&read, &sealed(b"b")).unwrap();
        assert_eq!(mode(), 0o600);
    }
}
