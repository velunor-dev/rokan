//! Where the master key and the item of a staged restore are kept.
//!
//! Linux keeps both in the Secret Service, or in password-protected files where there is none. The files decide once
//! they exist, and so does a vault without them: its key is in the service, so a missing service is an error and not a
//! reason to start over. Only a directory with neither asks the bus, on the first use, which is under the directory
//! lock. The answer holds for the process and for both items.
//!
//! `XDG_DATA_HOME` moves the Linux data directory, so items of any but the default one carry its path. The default
//! keeps the plain names, which survive a renamed home directory.
//!
//! shortcut: directories are compared as spelled, so one reached by two paths looks for two items; resolve links once
//! that happens to someone.

use rokan_core::keystore::{KeyStore, KeyStoreError, SystemKeyStore};
use std::path::Path;
use std::sync::Arc;

#[cfg(any(target_os = "linux", test))]
const FILES: [&str; 2] = ["vault-slots.json", "vault-restore.json"];
const ITEMS: [&str; 2] = ["vault-slots", "vault-restore"];

pub(super) type Opened = Result<Arc<dyn KeyStore>, KeyStoreError>;

#[cfg(not(target_os = "linux"))]
pub(super) fn open(_: &Path, _: &Path, service: &str) -> [Opened; 2] {
    ITEMS.map(|user| Ok(Arc::new(SystemKeyStore::new(service, user)?) as Arc<dyn KeyStore>))
}

#[cfg(target_os = "linux")]
pub(super) fn open(dir: &Path, default: &Path, service: &str) -> [Opened; 2] {
    let in_file = Arc::new(std::sync::OnceLock::new());
    let [main, restore] = items(dir, default);
    [(main, FILES[0]), (restore, FILES[1])].map(|(item, file)| {
        Ok(Arc::new(linux::Chosen {
            system: SystemKeyStore::new(service, &item)?,
            file: rokan_core::keystore::FileKeyStore::new(dir.join(file)),
            dir: dir.to_owned(),
            in_file: in_file.clone(),
        }) as Arc<dyn KeyStore>)
    })
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn items(dir: &Path, default: &Path) -> [String; 2] {
    ITEMS.map(|item| {
        if dir == default {
            item.to_owned()
        } else {
            format!("{item}:{}", dir.display())
        }
    })
}

#[cfg(any(target_os = "linux", test))]
fn keeps_files(dir: &Path, service_present: impl FnOnce() -> Result<bool, KeyStoreError>) -> Result<bool, KeyStoreError> {
    use rokan_core::datadir::{DB_FILE, RESET_TMP, ROOT_TMP};
    use rokan_core::vault::restore::STAGE_DIR;
    let any = |names: &[&str]| -> Result<bool, KeyStoreError> {
        for name in names {
            let found = dir.join(name).try_exists();
            if found.map_err(|e| KeyStoreError::Unavailable(format!("data directory: {}", e.kind())))? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if any(&FILES)? {
        return Ok(true);
    }
    if any(&[DB_FILE, ROOT_TMP, RESET_TMP, STAGE_DIR])? {
        return Ok(false);
    }
    service_present().map(|present| !present)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{KeyStore, KeyStoreError, SystemKeyStore, keeps_files};
    use rokan_core::keystore::{FileKeyStore, secret_service_present};
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};

    pub(super) struct Chosen {
        pub(super) system: SystemKeyStore,
        pub(super) file: FileKeyStore,
        pub(super) dir: PathBuf,
        pub(super) in_file: Arc<OnceLock<bool>>,
    }

    impl Chosen {
        fn store(&self) -> Result<&dyn KeyStore, KeyStoreError> {
            let in_file = match self.in_file.get() {
                Some(in_file) => *in_file,
                None => {
                    let in_file = keeps_files(&self.dir, secret_service_present)?;
                    *self.in_file.get_or_init(|| in_file)
                }
            };
            Ok(if in_file { &self.file } else { &self.system })
        }
    }

    impl KeyStore for Chosen {
        fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
            self.store()?.load()
        }

        fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
            self.store()?.create(bytes)
        }

        fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
            self.store()?.replace(expected, bytes)
        }

        fn delete(&self) -> Result<(), KeyStoreError> {
            self.store()?.delete()
        }

        fn password_only(&self) -> bool {
            self.in_file.get() == Some(&true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_decide_first_then_a_vault_then_the_bus() {
        for (present, expected) in [
            (vec![FILES[0]], true),
            (vec![FILES[1], "rokan.sqlite"], true),
            (vec!["rokan.sqlite"], false),
            (vec!["rokan.root.sqlite"], false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            for name in &present {
                std::fs::write(dir.path().join(name), b"").unwrap();
            }
            assert_eq!(keeps_files(dir.path(), || panic!("asked the bus")), Ok(expected), "{present:?}");
        }
        let empty = tempfile::tempdir().unwrap();
        std::fs::write(empty.path().join("rokan.lock"), b"").unwrap();
        assert_eq!(keeps_files(empty.path(), || Ok(true)), Ok(false));
        assert_eq!(keeps_files(empty.path(), || Ok(false)), Ok(true));
        assert!(keeps_files(empty.path(), || Err(KeyStoreError::Unavailable("bus".into()))).is_err());
    }

    #[test]
    fn only_a_moved_data_directory_names_its_items() {
        let default = Path::new("/home/u/.local/share/rokan");
        assert_eq!(items(default, default), ITEMS);
        let moved = Path::new("/home/u/snap/code/1/.local/share/rokan");
        let named = ITEMS.map(|item| format!("{item}:{}", moved.display()));
        assert_eq!(items(moved, default), named);
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a session bus with a key service"]
    fn a_service_keeps_the_items_of_two_directories() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let on = |dir: &Path| open(dir, first.path(), "Rokan.test").map(Result::unwrap);
        let stores = [on(first.path()), on(second.path())].concat();
        for (n, store) in stores.iter().enumerate() {
            store.create(&[n as u8]).unwrap();
        }
        for (n, store) in stores.iter().enumerate() {
            assert_eq!(store.load(), Ok(Some(vec![n as u8])));
            assert!(!store.password_only());
            store.delete().unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a process without a session bus"]
    fn without_a_service_both_items_stay_in_files() {
        let dir = tempfile::tempdir().unwrap();
        let open = || open(dir.path(), dir.path(), "Rokan.test").map(Result::unwrap);
        let [main, restore] = open();
        assert!(!main.password_only());
        assert_eq!(main.load(), Ok(None));
        assert!(main.password_only() && restore.password_only());
        assert!(matches!(main.create(b"plain"), Err(KeyStoreError::Rejected(_))));
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());

        std::fs::write(dir.path().join("rokan.sqlite"), b"").unwrap();
        let [main, _] = open();
        assert!(matches!(main.load(), Err(KeyStoreError::Unavailable(_))));
        assert!(!main.password_only());
    }
}
