use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::Connection;

use super::*;
use crate::connections::{ConnectionError, SecretChange};
use crate::datadir::{INIT_TMP, RESET_TMP};
use crate::keys::KeyError;
use crate::keys::tests::root_of;
use crate::keystore::{FileKeyStore, KeyStoreError, MemoryKeyStore};
use crate::ssh::manager_tests::Prompts;
use crate::ssh::{ConnectionManager, ManagerError, Settings};
use crate::testing::draft;
use crate::vault::kdf::{Purpose, RootKey, derive_key};
use crate::vault::keychain::{Protection, Unlock};
use crate::vault::password::{TEST_PARAMS, wrap};
use crate::vault::recovery;
use crate::vault::slots::Slot;

const SECRET: &[u8] = b"hunter2";

struct Fixture<K = MemoryKeyStore> {
    _tmp: tempfile::TempDir,
    path: PathBuf,
    keys: Arc<K>,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::with_keys(|_| MemoryKeyStore::new())
    }
}

impl<K: KeyStore + 'static> Fixture<K> {
    fn with_keys(keys: impl FnOnce(&Path) -> K) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().to_path_buf();
        let keys = Arc::new(keys(&path));
        Fixture { _tmp: tmp, path, keys }
    }

    fn manager(&self, vault: Arc<Mutex<Vault>>) -> Arc<ConnectionManager> {
        ConnectionManager::new(
            vault,
            tokio::runtime::Handle::current(),
            self.path.clone(),
            Arc::new(Prompts::default()),
            Settings::default(),
        )
    }

    fn open(&self) -> Result<OpenOutcome, VaultError> {
        self.open_with(self.keys.clone())
    }

    fn open_with(&self, keys: Arc<dyn KeyStore>) -> Result<OpenOutcome, VaultError> {
        Vault::open(DataDir::open(&self.path).unwrap(), keys)
    }

    fn ready(&self) -> Vault {
        match self.open().unwrap() {
            OpenOutcome::Ready(vault) => vault,
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    fn orphaned(&self) -> OrphanedVault {
        match self.open().unwrap() {
            OpenOutcome::RootMissing(orphan) => orphan,
            other => panic!("expected RootMissing, got {other:?}"),
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn seed(&self) {
        Connection::open(self.file(DB_FILE))
            .unwrap()
            .execute_batch(
                "CREATE TABLE extra (v TEXT);
                     INSERT INTO extra VALUES ('kept');
                     INSERT INTO secrets VALUES ('host', 'h1', 'password', x'01', 0);
                     INSERT INTO keys VALUES ('k1', 'n', 'a', 'p', 'f', 0, 0);",
            )
            .unwrap();
    }

    fn orphans(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(&self.path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| {
                let name = p.file_name().unwrap().to_str().unwrap();
                name.starts_with("rokan.orphaned-") && name.ends_with(".sqlite")
            })
            .collect();
        found.sort();
        found
    }
}

fn count(path: &Path, table: &str) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0))
        .unwrap()
}

fn foreign_database() -> Vec<u8> {
    let f = Fixture::new();
    f.ready();
    fs::read(f.file(DB_FILE)).unwrap()
}

fn other_list() -> SlotList {
    SlotList::new_direct(Uuid::from_u128(5), RootKey::from_bytes([3; 32]))
}

fn small(password: Option<&[u8]>) -> Option<(&[u8], Params)> {
    password.map(|password| (password, TEST_PARAMS))
}

fn protect(vault: &Vault, unlock: Unlock, password: Option<&[u8]>) -> Result<(), VaultError> {
    let keychain = vault.keychain();
    keychain.protect(&keychain.unlock(unlock)?, small(password))
}

fn seeded_fixture() -> (Fixture, RootKey, [u8; 16]) {
    let f = Fixture::new();
    let (root, id) = seeded(&f);
    (f, root, id)
}

fn seeded<K: KeyStore + 'static>(f: &Fixture<K>) -> (RootKey, [u8; 16]) {
    let vault = f.ready();
    vault.put_secret("host", "h1", "password", SECRET).unwrap();
    let root = vault.keychain().unlock(Unlock::Stored).unwrap().root().clone();
    (root, vault.root_key_id())
}

fn assert_secret(vault: &Vault) {
    assert_eq!(vault.get_secret("host", "h1", "password").unwrap().as_deref().map(Vec::as_slice), Some(SECRET));
}

fn unlocked_with(f: &Fixture, password: &[u8]) -> Vault {
    let mut vault = f.ready();
    assert!(vault.is_locked());
    let unlocked = vault.keychain().unlock(Unlock::Password(password)).unwrap();
    vault.set_key(unlocked.root()).unwrap();
    assert!(!vault.is_locked());
    vault
}

fn reopened(f: &Fixture, password: Option<&[u8]>) -> Vault {
    match password {
        Some(password) => unlocked_with(f, password),
        None => {
            let vault = f.ready();
            assert!(!vault.is_locked());
            vault
        }
    }
}

fn drop_root_key_id(path: &Path) {
    Connection::open(path)
        .unwrap()
        .execute("DELETE FROM meta WHERE key = 'root_key_id'", [])
        .unwrap();
}

fn connection_locked<T>(result: Result<T, ConnectionError>) -> bool {
    matches!(result, Err(ConnectionError::Vault(VaultError::Locked)))
}

struct DropWrites;

impl KeyStore for DropWrites {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        Ok(None)
    }

    fn create(&self, _: &[u8]) -> Result<(), KeyStoreError> {
        Ok(())
    }

    fn replace(&self, _: &[u8], _: &[u8]) -> Result<(), KeyStoreError> {
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Race {
    Create,
    BeforeReplace,
    AfterReplace,
}

struct RacingKeys {
    race: Race,
    inner: MemoryKeyStore,
    item: Vec<u8>,
}

impl RacingKeys {
    fn new(race: Race) -> Arc<Self> {
        Arc::new(Self {
            race,
            inner: MemoryKeyStore::new(),
            item: other_list().encode().unwrap().to_vec(),
        })
    }
}

impl KeyStore for RacingKeys {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        self.inner.load()
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        if matches!(self.race, Race::Create) && self.inner.contents().is_none() {
            self.inner.create(&self.item).unwrap();
        }
        self.inner.create(bytes)
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        match self.race {
            Race::Create => self.inner.replace(expected, bytes),
            Race::BeforeReplace => {
                self.inner.replace(&self.inner.contents().unwrap(), &self.item).unwrap();
                self.inner.replace(expected, bytes)
            }
            Race::AfterReplace => {
                self.inner.replace(expected, bytes)?;
                self.inner.replace(bytes, expected)
            }
        }
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.inner.delete()
    }
}

#[test]
fn fresh_init_persists_the_same_root_on_reopen() {
    let f = Fixture::new();
    let vault = f.ready();
    let list = SlotList::decode(&f.keys.contents().unwrap()).unwrap();
    assert_eq!(list.vault_id, vault.vault_id());
    assert_eq!(
        vault.store.meta().unwrap(),
        Meta {
            format_version: FORMAT_VERSION,
            vault_id: list.vault_id,
            root_key_id: list.root_key_id,
        }
    );
    assert!(**vault.vault_key.as_ref().unwrap() == *derive_key(&list.direct_root().unwrap(), &Purpose::Vault));
    assert!(!f.file(INIT_TMP).exists());
    let id = vault.vault_id();
    drop(vault);
    let keychain = f.keys.contents();
    assert_eq!(f.ready().vault_id(), id);
    assert_eq!(f.keys.contents(), keychain);
}

fn password_only() -> Fixture<FileKeyStore> {
    Fixture::with_keys(|path| FileKeyStore::new(path.join("vault-slots.json")))
}

fn password_needed(f: &Fixture<FileKeyStore>) -> DataDir {
    match f.open().unwrap() {
        OpenOutcome::PasswordNeeded(dir) => dir,
        other => panic!("expected PasswordNeeded, got {other:?}"),
    }
}

fn unlock_locked(f: &Fixture<FileKeyStore>, password: &[u8]) {
    let mut vault = f.ready();
    assert!(vault.is_locked());
    let keychain = vault.keychain();
    assert!(matches!(keychain.unlock(Unlock::Password(b"other")), Err(VaultError::WrongPassword)));
    vault.set_key(keychain.unlock(Unlock::Password(password)).unwrap().root()).unwrap();
}

#[test]
fn first_open_asks_for_a_password() {
    let f = password_only();
    for _ in 0..2 {
        drop(password_needed(&f));
        let names: Vec<_> = fs::read_dir(&f.path).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["rokan.lock"]);
    }
}

#[test]
fn create_with_password_opens_and_locks() {
    let f = password_only();
    let mut vault = Vault::create(password_needed(&f), f.keys.clone(), (b"pw", TEST_PARAMS)).unwrap();
    assert!(!vault.is_locked());
    vault.put_secret("host", "h1", "password", SECRET).unwrap();
    assert_secret(&vault);
    drop(vault);

    vault = f.ready();
    assert!(vault.is_locked());
    vault.set_key(vault.keychain().unlock(Unlock::Password(b"pw")).unwrap().root()).unwrap();
    assert_secret(&vault);
    drop(vault);

    let again = Vault::create(DataDir::open(&f.path).unwrap(), f.keys.clone(), (b"new", TEST_PARAMS));
    assert!(matches!(again, Err(VaultError::RecoveryNeeded)));
    unlock_locked(&f, b"pw");
}

#[test]
fn create_with_password_survives_a_kill_at_every_step() {
    if std::env::var_os("ROKAN_TEST_ROOT_STEP").is_some() {
        let path = std::env::current_dir().unwrap();
        let keys = Arc::new(FileKeyStore::new(path.join("vault-slots.json")));
        Vault::create(DataDir::open(&path).unwrap(), keys, (b"pw", TEST_PARAMS)).unwrap();
        panic!("missed fault point");
    }
    let whole = SlotList::new_password(Uuid::from_u128(1), &RootKey::from_bytes([1; 32]), b"pw", TEST_PARAMS).unwrap();
    let whole = whole.encode().unwrap();
    for torn in [0, whole.len() / 2, whole.len()] {
        let f = password_only();
        fs::write(f.file("vault-slots.tmp"), &whole[..torn]).unwrap();
        Vault::create(password_needed(&f), f.keys.clone(), (b"again", TEST_PARAMS)).unwrap();
        unlock_locked(&f, b"again");
    }
    for step in [Step::ItemCreated, Step::InitBuilt, Step::InitInstalled] {
        let f = password_only();
        abort_at(step, "vault::open::tests::create_with_password_survives_a_kill_at_every_step", &f.path);
        unlock_locked(&f, b"pw");
    }
}

fn abort_at(step: Step, test: &str, dir: &Path) {
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env("ROKAN_TEST_ROOT_STEP", format!("{step:?}"))
        .current_dir(dir)
        .status()
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGABRT));
    }
    #[cfg(not(unix))]
    assert!(!status.success());
}

#[test]
fn keychain_written_db_missing() {
    let f = Fixture::new();
    write_keychain(&*f.keys, &other_list()).unwrap();
    let vault = f.ready();
    assert_eq!(vault.vault_id(), Uuid::from_u128(5));
    assert!(**vault.vault_key.as_ref().unwrap() == *derive_key(&RootKey::from_bytes([3; 32]), &Purpose::Vault));
    assert_eq!(f.keys.contents().unwrap(), other_list().encode().unwrap().to_vec());
}

#[test]
fn stale_init_tmp_removed() {
    let f = Fixture::new();
    fs::write(f.file(INIT_TMP), b"garbage").unwrap();
    f.ready();
    assert!(!f.file(INIT_TMP).exists());
}

#[test]
fn unavailable_keystore_never_creates_or_changes_the_database() {
    let f = Fixture::new();
    f.keys.fail_next_load(KeyStoreError::Unavailable("locked".into()));
    assert!(matches!(f.open(), Err(VaultError::KeyStoreUnavailable(m)) if m == "locked"));
    assert!(!f.file(DB_FILE).exists());
    assert_eq!(f.keys.contents(), None);

    f.ready();
    let before = fs::read(f.file(DB_FILE)).unwrap();
    f.keys.fail_next_load(KeyStoreError::Unavailable("locked".into()));
    assert!(matches!(f.open(), Err(VaultError::KeyStoreUnavailable(_))));
    assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
}

#[test]
fn readback_mismatch_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let result = Vault::open(DataDir::open(tmp.path()).unwrap(), Arc::new(DropWrites));
    assert!(matches!(result, Err(VaultError::KeyStoreUnconfirmed)));
    assert!(!tmp.path().join(DB_FILE).exists());
    assert!(!tmp.path().join(INIT_TMP).exists());
}

#[test]
fn root_missing() {
    let f = Fixture::new();
    let old = f.ready().vault_id();
    f.seed();
    f.keys.delete().unwrap();
    let vault = f.orphaned().reset(None).unwrap();
    let new = vault.vault_id();
    assert_ne!(new, old);
    assert_eq!(SlotList::decode(&f.keys.contents().unwrap()).unwrap().vault_id, new);
    drop(vault);
    assert_eq!(f.ready().vault_id(), new);
    let orphans = f.orphans();
    assert_eq!(orphans.len(), 1);
    assert_eq!(count(&orphans[0], "secrets"), 1);
    assert_eq!(count(&orphans[0], "keys"), 1);
    assert_eq!(count(&f.file(DB_FILE), "secrets"), 0);
    assert_eq!(count(&f.file(DB_FILE), "keys"), 0);
    assert_eq!(count(&f.file(DB_FILE), "extra"), 1);
    assert!(!f.file(RESET_TMP).exists());
}

#[test]
fn reset_interrupted_after_keychain_or_orphan() {
    for (damaged, stop_after_orphan) in [(false, false), (false, true), (true, false), (true, true)] {
        let f = Fixture::new();
        f.ready();
        f.seed();
        f.keys.delete().unwrap();
        if damaged {
            drop_root_key_id(&f.file(DB_FILE));
        }
        let OrphanedVault { dir, store, keystore, .. } = f.orphaned();
        let (list, _) = new_slots(&*f.keys, None).unwrap();
        prepare_reset(&dir, &store, &list).unwrap();
        write_keychain(&*keystore, &list).unwrap();
        if stop_after_orphan {
            orphan_db(&dir, store).unwrap();
            assert!(!f.file(DB_FILE).exists());
        } else {
            drop(store);
        }
        drop(dir);
        let case = format!("damaged {damaged}, stop after orphan {stop_after_orphan}");
        let vault = f.ready();
        assert_eq!(vault.vault_id(), list.vault_id, "{case}");
        assert_eq!(vault.store.meta().unwrap().root_key_id, list.root_key_id, "{case}");
        drop(vault);
        assert_eq!(f.orphans().len(), 1, "{case}");
        assert_eq!(count(&f.file(DB_FILE), "secrets"), 0, "{case}");
        assert_eq!(count(&f.file(DB_FILE), "extra"), 1, "{case}");
        assert!(!f.file(RESET_TMP).exists(), "{case}");
    }
}

#[test]
fn mismatch() {
    let f = Fixture::new();
    let id = f.ready().vault_id();
    let stale_reset = SlotList::new_direct(Uuid::from_u128(6), RootKey::from_bytes([4; 32]));
    for list in [other_list(), SlotList::new_direct(id, RootKey::from_bytes([3; 32]))] {
        let other = list.encode().unwrap().to_vec();
        f.keys.delete().unwrap();
        f.keys.create(&other).unwrap();
        Store::create_atomic(&DataDir::open(&f.path).unwrap(), TempDb::Reset, &meta_of(&stale_reset)).unwrap();
        let before = fs::read(f.file(DB_FILE)).unwrap();
        assert!(matches!(f.open(), Err(VaultError::Mismatch)));
        assert_eq!(f.keys.contents(), Some(other));
        assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
        assert!(!f.file(RESET_TMP).exists());
        assert!(f.orphans().is_empty());
    }
}

#[test]
fn unusable_and_unknown_slots_leave_the_keychain_and_database_intact() {
    fn reject(f: &Fixture, item: Vec<u8>, error: SlotError, existing: bool) {
        if existing {
            f.keys.delete().unwrap();
        }
        f.keys.create(&item).unwrap();
        let db = f.file(DB_FILE);
        let before = existing.then(|| fs::read(&db).unwrap());
        assert!(matches!(f.open(),Err(VaultError::Slots(e)) if e==error), "{error:?}, existing={existing}");
        assert_eq!(f.keys.contents(), Some(item));
        if let Some(bytes) = before {
            assert_eq!(fs::read(db).unwrap(), bytes);
        } else {
            assert!(!db.exists());
        }
    }
    let f = Fixture::new();
    let unknown = br#"{"v":2}"#.to_vec();
    reject(&f, unknown.clone(), SlotError::UnsupportedVersion(2), false);
    f.keys.delete().unwrap();
    f.ready();
    reject(&f, unknown, SlotError::UnsupportedVersion(2), true);

    let root = RootKey::from_bytes([1; 32]);
    let direct = || Slot::Direct { root: root.clone() };
    let password = || Slot::Password(wrap(Uuid::from_u128(1), &root, b"pw", TEST_PARAMS).unwrap());
    let shapes = [vec![], vec![direct(), direct()], vec![direct(), password()], vec![password(), password()]];
    for slots in shapes {
        let f = Fixture::new();
        let item = SlotList {
            slots,
            ..SlotList::new_direct(Uuid::from_u128(1), root.clone())
        }
        .encode()
        .unwrap()
        .to_vec();
        reject(&f, item, SlotError::NoUsableSlot, false);
    }
    let (f, root, _) = seeded_fixture();
    let id = f.ready().vault_id();
    let item = SlotList {
        slots: vec![
            Slot::Direct { root: root.clone() },
            Slot::Password(wrap(id, &root, b"pw", TEST_PARAMS).unwrap()),
        ],
        ..SlotList::new_direct(id, root.clone())
    }
    .encode()
    .unwrap()
    .to_vec();
    reject(&f, item, SlotError::NoUsableSlot, true);
}

#[test]
fn init_cleanup_failure_keeps_keychain_empty() {
    let f = Fixture::new();
    fs::create_dir(f.file(INIT_TMP)).unwrap();
    fs::write(f.file(INIT_TMP).join("x"), b"x").unwrap();
    assert!(matches!(f.open(), Err(VaultError::Store(StoreError::Io(_)))));
    assert_eq!(f.keys.contents(), None);
    assert!(!f.file(DB_FILE).exists());
}

#[test]
fn reset_refuses_reappeared_root() {
    let f = Fixture::new();
    f.ready();
    f.keys.delete().unwrap();
    let orphan = f.orphaned();
    let reappeared = other_list().encode().unwrap().to_vec();
    f.keys.create(&reappeared).unwrap();
    let before = fs::read(f.file(DB_FILE)).unwrap();
    assert!(matches!(orphan.reset(None), Err(VaultError::RootReappeared)));
    assert_eq!(f.keys.contents(), Some(reappeared));
    assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
    assert!(f.orphans().is_empty());
}

#[test]
fn reset_and_recovery_refuse_a_root_created_before_write() {
    for recover in [false, true] {
        let f = Fixture::new();
        let root = if recover {
            Some(seeded(&f).0)
        } else {
            f.ready();
            None
        };
        let keys = RacingKeys::new(Race::Create);
        let OpenOutcome::RootMissing(orphan) = f.open_with(keys.clone()).unwrap() else {
            panic!("expected RootMissing");
        };
        let before = fs::read(f.file(DB_FILE)).unwrap();
        let result = match root {
            Some(root) => orphan.recover(&root, None),
            None => orphan.reset(None),
        };
        assert!(matches!(result, Err(VaultError::RootReappeared)), "recover={recover}");
        assert_eq!(keys.inner.contents(), Some(keys.item.clone()));
        assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
        assert!(f.orphans().is_empty());
    }
}

#[test]
fn init_refuses_item_created_before_write() {
    let f = Fixture::new();
    let keys = RacingKeys::new(Race::Create);
    assert!(matches!(f.open_with(keys.clone()), Err(VaultError::RootReappeared)));
    assert_eq!(keys.inner.contents(), Some(keys.item.clone()));
    assert!(!f.file(DB_FILE).exists());
    let Ok(OpenOutcome::Ready(vault)) = f.open_with(keys.clone()) else {
        panic!("expected Ready");
    };
    assert_eq!(vault.vault_id(), Uuid::from_u128(5));
    assert_eq!(keys.inner.contents(), Some(keys.item.clone()));
}

#[test]
fn invalid_reset_tmp_removed_when_db_present() {
    for content in [&b"garbage"[..], &[][..]] {
        let f = Fixture::new();
        write_keychain(&*f.keys, &other_list()).unwrap();
        f.ready();

        let id = Uuid::from_u128(6);
        f.keys.delete().unwrap();
        f.keys
            .create(&SlotList::new_direct(id, RootKey::from_bytes([4; 32])).encode().unwrap())
            .unwrap();
        fs::write(f.file(RESET_TMP), content).unwrap();
        assert!(matches!(f.open(), Err(VaultError::Mismatch)));
        assert!(!f.file(RESET_TMP).exists());
        assert!(f.orphans().is_empty());
    }
}

fn interrupted_after_orphan(f: &Fixture) -> SlotList {
    f.ready();
    f.seed();
    f.keys.delete().unwrap();
    let OrphanedVault { dir, store, keystore, .. } = f.orphaned();
    let (list, _) = new_slots(&*f.keys, None).unwrap();
    prepare_reset(&dir, &store, &list).unwrap();
    write_keychain(&*keystore, &list).unwrap();
    orphan_db(&dir, store).unwrap();
    list
}

#[test]
fn keychain_lost_after_orphan_needs_recovery() {
    let f = Fixture::new();
    interrupted_after_orphan(&f);
    f.keys.delete().unwrap();
    let snapshot = fs::read(f.file(RESET_TMP)).unwrap();
    let orphan = fs::read(&f.orphans()[0]).unwrap();
    assert!(matches!(f.open(), Err(VaultError::RecoveryNeeded)));
    assert_eq!(f.keys.contents(), None);
    assert!(!f.file(DB_FILE).exists());
    assert_eq!(fs::read(f.file(RESET_TMP)).unwrap(), snapshot);
    assert_eq!(fs::read(&f.orphans()[0]).unwrap(), orphan);
}

#[test]
fn unusable_reset_tmp_without_db_needs_recovery() {
    let other_vault = foreign_database();
    let without_meta = {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::open(tmp.path()).unwrap();
        Store::create_atomic(&dir, TempDb::Init, &meta_of(&other_list())).unwrap();
        let path = dir.path().join(INIT_TMP);
        Connection::open(&path).unwrap().execute("DELETE FROM meta", []).unwrap();
        fs::read(path).unwrap()
    };
    for content in [&b"garbage"[..], &[][..], &other_vault[..], &without_meta[..]] {
        let f = Fixture::new();
        write_keychain(&*f.keys, &other_list()).unwrap();
        fs::write(f.file(RESET_TMP), content).unwrap();
        assert!(matches!(f.open(), Err(VaultError::RecoveryNeeded)));
        assert!(f.file(RESET_TMP).exists());
        assert!(!f.file(DB_FILE).exists());
        assert_eq!(f.keys.contents().unwrap(), other_list().encode().unwrap().to_vec());
    }
}

fn set_format_version(path: &Path, version: u16) {
    Connection::open(path)
        .unwrap()
        .execute("UPDATE meta SET value = ?1 WHERE key = 'format_version'", [version.to_be_bytes()])
        .unwrap();
}

#[test]
fn unsupported_db_format_rejected() {
    let f = Fixture::new();
    f.ready();
    set_format_version(&f.file(DB_FILE), 2);
    let before = fs::read(f.file(DB_FILE)).unwrap();
    assert!(matches!(f.open(), Err(VaultError::UnsupportedFormat(2))));
    f.keys.delete().unwrap();
    assert!(matches!(f.open(), Err(VaultError::UnsupportedFormat(2))));
    assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
    assert!(f.orphans().is_empty());
}

#[test]
fn unsupported_reset_tmp_format_rejected() {
    let f = Fixture::new();
    interrupted_after_orphan(&f);
    set_format_version(&f.file(RESET_TMP), 2);
    assert!(matches!(f.open(), Err(VaultError::UnsupportedFormat(2))));
    assert!(f.file(RESET_TMP).exists());
    assert!(!f.file(DB_FILE).exists());
}

fn newer_schema_reset_tmp(list: &SlotList) -> (Vec<u8>, i64) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path()).unwrap();
    Store::create_atomic(&dir, TempDb::Init, &meta_of(list)).unwrap();
    let conn = Connection::open(dir.path().join(INIT_TMP)).unwrap();
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
    conn.pragma_update(None, "user_version", version + 1).unwrap();
    drop(conn);
    (fs::read(dir.path().join(INIT_TMP)).unwrap(), version + 1)
}

#[test]
fn newer_schema_reset_tmp_is_kept_and_reported() {
    for with_db in [true, false] {
        let f = Fixture::new();
        if with_db {
            f.ready();
            f.keys.delete().unwrap();
        }
        let (content, newer) = newer_schema_reset_tmp(&other_list());
        write_keychain(&*f.keys, &other_list()).unwrap();
        fs::write(f.file(RESET_TMP), &content).unwrap();
        let db = fs::read(f.file(DB_FILE)).ok();
        let result = f.open();
        assert!(
            matches!(result, Err(VaultError::Store(StoreError::UnsupportedSchema(v))) if v == newer),
            "with_db {with_db}: {result:?}"
        );
        assert_eq!(fs::read(f.file(RESET_TMP)).unwrap(), content);
        assert_eq!(fs::read(f.file(DB_FILE)).ok(), db);
        assert_eq!(f.keys.contents().unwrap(), other_list().encode().unwrap().to_vec());
        assert!(f.orphans().is_empty());
    }
}

#[test]
fn unreadable_reset_tmp_kept() {
    let f = Fixture::new();
    write_keychain(&*f.keys, &other_list()).unwrap();
    fs::create_dir(f.file(RESET_TMP)).unwrap();
    assert!(matches!(f.open(), Err(VaultError::Store(_))));
    assert!(f.file(RESET_TMP).is_dir());
    assert!(!f.file(DB_FILE).exists());
}

#[test]
fn locked_vault_rejects_wrong_password_and_foreign_root_until_unlocked() {
    let f = Fixture::new();
    let vault = f.ready();
    let stored = vault.create_connection(draft("stored", "h1")).unwrap();
    let bare = vault.create_connection(draft("bare", "h2")).unwrap().id;
    vault.set_connection_password(stored.id, Some("secret")).unwrap();
    vault.record_command("ls").unwrap();
    protect(&vault, Unlock::Stored, Some(b"pw")).unwrap();
    drop(vault);

    let mut vault = f.ready();
    assert!(vault.is_locked());
    assert!(connection_locked(vault.connection_password(stored.id)));
    assert!(connection_locked(vault.connection_password(bare)));
    assert!(matches!(vault.list_commands(), Err(VaultError::Locked)));
    let password = SecretChange::Set(Zeroizing::new("new".to_owned()));
    let version = vault.get_connection(stored.id).unwrap().unwrap().edit_version;
    assert!(connection_locked(vault.save_connection(
        Some(stored.id),
        draft("stored", "h1"),
        Some(version),
        password,
        SecretChange::Keep
    )));
    assert_eq!(vault.get_connection(stored.id).unwrap().unwrap().edit_version, version);

    let before = f.keys.contents();
    assert!(matches!(vault.keychain().unlock(Unlock::Password(b"bad")), Err(VaultError::WrongPassword)));
    assert_eq!(f.keys.contents(), before);
    assert!(vault.is_locked());
    assert!(matches!(
        vault.set_key(&RootKey::from_bytes([9; 32])),
        Err(VaultError::Recovery(RecoveryError::OtherVault))
    ));
    assert!(vault.is_locked());
    let unlocked = vault.keychain().unlock(Unlock::Password(b"pw")).unwrap();
    vault.set_key(unlocked.root()).unwrap();
    assert!(!vault.is_locked());
    assert_eq!(vault.connection_password(stored.id).unwrap().as_deref().map(String::as_str), Some("secret"));
    assert_eq!(vault.connection_password(bare).unwrap(), None);
    assert_eq!(vault.list_commands().unwrap()[0].line, "ls");
    vault.clear_key();
    assert!(vault.is_locked());
    assert!(connection_locked(vault.connection_password(stored.id)));
}

#[test]
fn password_replacement_preserves_secrets_across_failures_stale_writes_and_removal() {
    let f = Fixture::new();
    seeded(&f);
    protect(&f.ready(), Unlock::Stored, Some(b"pw")).unwrap();

    assert_secret(&unlocked_with(&f, b"pw"));

    for password in [Some(&b"pw2"[..]), None] {
        let vault = f.ready();
        let keychain = vault.keychain();
        let unlocked = keychain.unlock(Unlock::Password(b"pw")).unwrap();
        let before = f.keys.contents();
        f.keys.fail_next_store(KeyStoreError::Unavailable("down".into()));
        assert!(matches!(keychain.protect(&unlocked, small(password)), Err(VaultError::KeyStoreUnavailable(_))));
        assert_eq!(f.keys.contents(), before);
        assert!(vault.is_locked());
        drop(vault);
        assert_secret(&unlocked_with(&f, b"pw"));
    }
    let vault = f.ready();
    let keychain = vault.keychain();
    let a = keychain.unlock(Unlock::Password(b"pw")).unwrap();
    let b = keychain.unlock(Unlock::Password(b"pw")).unwrap();
    keychain.protect(&b, small(Some(b"pw2"))).unwrap();
    let after = f.keys.contents();
    assert!(matches!(keychain.protect(&a, small(Some(b"pw3"))), Err(VaultError::KeyStoreChanged)));
    assert_eq!(f.keys.contents(), after);
    drop(vault);

    assert!(matches!(f.ready().keychain().unlock(Unlock::Password(b"pw")), Err(VaultError::WrongPassword)));
    assert_secret(&unlocked_with(&f, b"pw2"));
    protect(&f.ready(), Unlock::Password(b"pw2"), None).unwrap();
    assert_secret(&reopened(&f, None));
}

#[test]
fn competing_keychain_writes_are_detected_before_and_after_replace() {
    for race in [Race::BeforeReplace, Race::AfterReplace] {
        let f = Fixture::new();
        let keys = RacingKeys::new(race);
        let Ok(OpenOutcome::Ready(vault)) = f.open_with(keys.clone()) else {
            panic!("expected Ready");
        };
        let keychain = vault.keychain();
        let unlocked = keychain.unlock(Unlock::Stored).unwrap();
        let direct = keys.inner.contents().unwrap();
        let result = keychain.protect(&unlocked, small(Some(b"pw")));
        if matches!(race, Race::BeforeReplace) {
            assert!(matches!(result, Err(VaultError::KeyStoreChanged)), "{race:?}");
            assert_eq!(keys.inner.contents(), Some(keys.item.clone()));
        } else {
            assert!(matches!(result, Err(VaultError::KeyStoreUnconfirmed)), "{race:?}");
            assert_eq!(keys.inner.contents(), Some(direct));
            assert_eq!(keychain.protection().unwrap(), Protection::Stored);
        }
    }
}

#[test]
fn written_but_not_read_back() {
    let (f, root, id) = seeded_fixture();
    let lost_read = || f.keys.fail_next_load(KeyStoreError::Unavailable("gone".into()));
    let steps: [(Unlock, Option<&[u8]>); 3] = [
        (Unlock::Stored, Some(b"pw")),
        (Unlock::Password(b"pw"), Some(b"pw2")),
        (Unlock::Password(b"pw2"), None),
    ];
    for (unlock, password) in steps {
        let vault = f.ready();
        let keychain = vault.keychain();
        let unlocked = keychain.unlock(unlock).unwrap();
        lost_read();
        assert!(matches!(keychain.protect(&unlocked, small(password)), Err(VaultError::KeyStoreUnconfirmed)));
        drop(vault);
        let vault = reopened(&f, password);
        assert_eq!(vault.root_key_id(), id);
        assert_secret(&vault);
    }
    for password in [None, Some(&b"pw"[..])] {
        f.keys.delete().unwrap();
        let orphan = f.orphaned();
        lost_read();
        assert!(matches!(orphan.recover(&root, small(password)), Err(VaultError::KeyStoreUnconfirmed)));
        let vault = reopened(&f, password);
        assert_eq!(vault.root_key_id(), id);
        assert_secret(&vault);
    }
}

#[test]
fn recovery_unlocks_and_resets_the_password() {
    let (f, root, _) = seeded_fixture();
    protect(&f.ready(), Unlock::Stored, Some(b"pw")).unwrap();
    let mut vault = f.ready();
    let keychain = vault.keychain();
    let other = recovery::words(&RootKey::from_bytes([9; 32]));
    assert!(matches!(
        keychain.unlock(Unlock::Recovery(other.as_str())),
        Err(VaultError::Recovery(RecoveryError::OtherVault))
    ));
    let unlocked = keychain.unlock(Unlock::Recovery(recovery::words(&root).as_str())).unwrap();
    vault.set_key(unlocked.root()).unwrap();
    assert_secret(&vault);
    keychain.protect(&unlocked, small(Some(b"new"))).unwrap();
    drop(vault);
    assert_secret(&unlocked_with(&f, b"new"));
}

#[test]
fn recovery_drops_local_sessions_before_creating_keys() {
    let source = Fixture::new();
    let (root, _) = seeded(&source);
    source.ready().save_cloud_session(Some(b"local session")).unwrap();
    for temporary in [false, true] {
        let target = Fixture::new();
        fs::copy(source.file(DB_FILE), target.file(if temporary { ROOT_TMP } else { DB_FILE })).unwrap();
        let recovered = target.orphaned().recover(&root, None).unwrap();
        assert_secret(&recovered);
        assert!(recovered.cloud_session().unwrap().is_none());
        drop(recovered);
        assert!(target.ready().cloud_session().unwrap().is_none());
    }
    let f = source;
    f.keys.delete().unwrap();
    Connection::open(f.file(DB_FILE))
        .unwrap()
        .execute_batch("CREATE TRIGGER stop_cleanup BEFORE DELETE ON secrets BEGIN SELECT RAISE(ABORT, 'denied'); END;")
        .unwrap();
    assert!(f.orphaned().recover(&root, None).is_err());
    assert!(f.keys.load().unwrap().is_none());
}

#[test]
fn recovery_rejects_a_foreign_root_then_accepts_the_original() {
    let (f, root, id) = seeded_fixture();
    f.keys.delete().unwrap();
    let orphan = f.orphaned();
    let other = RootKey::from_bytes([9; 32]);
    assert!(!orphan.matches(&other));
    assert!(orphan.matches(&root));
    let before = fs::read(f.file(DB_FILE)).unwrap();
    assert!(matches!(orphan.recover(&other, None), Err(VaultError::Recovery(RecoveryError::OtherVault))));
    assert_eq!(f.keys.contents(), None);
    assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
    assert!(f.orphans().is_empty());
    let orphan = f.orphaned();
    assert!(orphan.recoverable());
    let vault = orphan.recover(&root, None).unwrap();
    assert!(!vault.is_locked());
    assert_eq!(vault.root_key_id(), id);
    assert_secret(&vault);
    drop(vault);
    assert_secret(&reopened(&f, None));
    assert!(f.orphans().is_empty());
}

#[test]
fn damaged_meta_without_keychain_is_not_recoverable() {
    let (f, root, _) = seeded_fixture();
    f.keys.delete().unwrap();
    drop_root_key_id(&f.file(DB_FILE));
    let orphan = f.orphaned();
    assert!(!orphan.recoverable());
    assert!(!orphan.matches(&root));
    assert!(matches!(orphan.recover(&root, None), Err(VaultError::NotRecoverable)));
    assert_eq!(f.keys.contents(), None);
    let id = f.orphaned().reset(None).unwrap().vault_id();
    assert_eq!(f.ready().vault_id(), id);
    assert_eq!(f.orphans().len(), 1);
}

#[test]
fn damaged_meta_with_keychain_and_no_matching_reset_tmp_is_malformed() {
    let other_vault = foreign_database();
    for foreign in [None, Some(&other_vault)] {
        let f = Fixture::new();
        f.ready();
        f.seed();
        drop_root_key_id(&f.file(DB_FILE));
        if let Some(content) = foreign {
            fs::write(f.file(RESET_TMP), content).unwrap();
        }
        let item = f.keys.contents();
        let before = fs::read(f.file(DB_FILE)).unwrap();
        assert!(matches!(f.open(), Err(VaultError::Store(StoreError::Malformed))));
        assert_eq!(fs::read(f.file(DB_FILE)).unwrap(), before);
        assert_eq!(fs::read(f.file(RESET_TMP)).ok().as_ref(), foreign);
        assert_eq!(f.keys.contents(), item);
        assert!(f.orphans().is_empty());
    }
}

#[tokio::test]
async fn set_key_opens_stored_keys_on_every_unlock_path_after_change() {
    for password in [None, Some(&b"pw"[..])] {
        let f = Fixture::new();
        let vault = f.ready();
        let key = vault.generate_ed25519("web").unwrap();
        let private = vault.private_key(key.id).unwrap();
        if password.is_some() {
            protect(&vault, Unlock::Stored, password).unwrap();
        }
        let unlocked = vault.keychain().unlock(password.map_or(Unlock::Stored, Unlock::Password)).unwrap();
        let new = RootKey::generate().unwrap();
        f.manager(Arc::new(Mutex::new(vault))).change_root(&unlocked, &new, small(password)).unwrap();
        let mut vault = reopened(&f, password);
        assert!(vault.private_key(key.id).unwrap() == private);
        let recovered = vault.keychain().unlock(Unlock::Recovery(recovery::words(&new).as_str())).unwrap();
        vault.clear_key();
        vault.set_key(recovered.root()).unwrap();
        assert!(vault.private_key(key.id).unwrap() == private);
        drop(vault);
        f.keys.delete().unwrap();
        let vault = f.orphaned().recover(&new, small(password)).unwrap();
        assert!(vault.private_key(key.id).unwrap() == private);
    }
}

#[tokio::test]
async fn root_switch_rejects_a_changed_keychain_at_commit() {
    let f = Fixture::new();
    let vault = f.ready();
    let kc = vault.keychain();
    let unlocked = kc.unlock(Unlock::Stored).unwrap();
    let new = RootKey::from_bytes([42; 32]);
    let expected = Zeroizing::new(f.keys.contents().unwrap());
    let different = list_for(&*f.keys, vault.vault_id(), unlocked.root(), small(Some(b"pw")))
        .unwrap()
        .encode()
        .unwrap();
    f.keys.replace(&expected, &different).unwrap();
    let vault = Arc::new(std::sync::Mutex::new(vault));
    let manager = f.manager(vault.clone());
    assert!(matches!(
        manager.change_root(&unlocked, &new, None),
        Err(ManagerError::Profile(ConnectionError::Vault(VaultError::KeyStoreChanged)))
    ));
    assert!(f.keys.contents().as_deref() == Some(different.as_slice()));
    assert_ne!(vault.lock().unwrap().root_key_id(), root_key_id(&new));
}

pub(super) mod root_change {
    use std::cell::Cell;
    use std::io::{self, Write};

    use super::*;
    use crate::datadir::ROOT_TMP;
    use crate::vault::keychain::PreparedRoot;

    thread_local! {
        pub(in crate::vault::open) static FAIL: Cell<Option<Step>> = const { Cell::new(None) };
    }

    fn new_root() -> RootKey {
        RootKey::from_bytes([97; 32])
    }

    fn prepared(vault: &Vault, pw: Option<&[u8]>) -> PreparedRoot {
        let chain = vault.keychain();
        let unlocked = chain.unlock(pw.map_or(Unlock::Stored, Unlock::Password)).unwrap();
        chain.prepare_root(&unlocked, &new_root(), small(pw)).unwrap()
    }

    fn switch(vault: &mut Vault, prepared: &PreparedRoot) -> Result<(), VaultError> {
        vault.change_root(&new_root(), prepared)
    }

    #[test]
    fn root_change_reencrypts_call_args() {
        let f = Fixture::new();
        let mut v = f.ready();
        let call = crate::audit::test_call();
        let (id, args) = (call.row.id, call.args);
        v.record_call(call).unwrap();
        let data = |v: &Vault| -> (Vec<u8>, Vec<u8>) {
            v.store
                .conn
                .query_row("SELECT public, args FROM audit_key, tool_calls", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        };
        let before = data(&v);
        let p = prepared(&v, None);
        switch(&mut v, &p).unwrap();
        let after = data(&v);
        assert_ne!(before.0, after.0);
        assert_ne!(before.1, after.1);
        assert_eq!(v.call_args(id).unwrap(), args);
        v.clear_key();
        let new = crate::audit::test_call();
        let new_id = new.row.id;
        v.record_call(new).unwrap();
        drop(v);
        let reopened = f.ready();
        assert_eq!(reopened.call_args(id).unwrap(), args);
        assert_eq!(reopened.call_args(new_id).unwrap(), args);
    }

    #[test]
    fn change_root_rewraps_and_installs_new_root() {
        let f = Fixture::new();
        let mut v = f.ready();
        let key = v.generate_ed25519("stored").unwrap();
        let private = v.private_key(key.id).unwrap();
        let conn = v.create_connection(draft("fixture", "host.example")).unwrap().id;
        v.set_connection_password(conn, Some("login")).unwrap();
        v.set_proxy_password(conn, Some("proxy")).unwrap();
        v.record_command("first").unwrap();
        let history = v.record_command("second").unwrap();
        let recent = v.record_recent_paths(conn, &[(true, "/srv".into())]).unwrap();
        v.store
            .conn
            .execute(
                "INSERT INTO recent_paths (id, connection, folder, used_at, path) VALUES ('bad', ?1, 0, 0, x'ff')",
                [conn.to_string()],
            )
            .unwrap();
        let p = prepared(&v, None);
        switch(&mut v, &p).unwrap();
        assert_eq!(v.root_key_id(), root_key_id(&new_root()));
        assert!(f.keys.contents().as_deref() == Some(p.list.as_slice()));
        assert!(v.private_key(key.id).unwrap() == private);
        assert!(v.connection_password(conn).unwrap().unwrap().as_str() == "login");
        assert!(v.proxy_password(conn).unwrap().unwrap().as_str() == "proxy");
        assert_eq!(v.list_commands().unwrap(), history);
        assert_eq!(v.list_recent_paths().unwrap(), recent);
        assert_eq!(count(&f.file(DB_FILE), "recent_paths"), 1);
        assert!(f.orphans().is_empty());
    }

    #[test]
    fn change_root_with_password_slot_unlocks_with_same_password() {
        let f = Fixture::new();
        let mut v = f.ready();
        protect(&v, Unlock::Stored, Some(b"pw")).unwrap();
        let p = prepared(&v, Some(b"pw"));
        switch(&mut v, &p).unwrap();
        drop(v);
        assert_eq!(unlocked_with(&f, b"pw").root_key_id(), root_key_id(&new_root()));
    }

    #[test]
    fn changed_protection_or_keystore_rejects_root_switch() {
        for changed_protection in [true, false] {
            let (f, root, id) = seeded_fixture();
            let mut v = f.ready();
            let p = prepared(&v, None);
            if changed_protection {
                protect(&v, Unlock::Stored, Some(b"pw")).unwrap();
            } else {
                f.keys.fail_next_store(KeyStoreError::Changed);
            }
            let current = f.keys.contents();
            assert!(matches!(switch(&mut v, &p), Err(VaultError::KeyStoreChanged)));
            assert!(f.keys.contents() == current, "changed protection: {changed_protection}");
            assert_eq!(v.root_key_id(), id);
            if changed_protection {
                v.set_key(&root).unwrap();
            }
            assert_secret(&v);
            assert!(!f.file(ROOT_TMP).exists());
        }
    }

    #[derive(Clone, Copy)]
    enum AfterReplace {
        Old,
        New,
        Missing,
        Unreadable,
        Third,
        ReadbackFails,
        UnconfirmedOld,
        ChangedThird,
    }

    struct FailingReplace {
        inner: Arc<MemoryKeyStore>,
        after: AfterReplace,
    }

    impl KeyStore for FailingReplace {
        fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
            self.inner.load()
        }

        fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
            self.inner.create(bytes)
        }

        fn replace(&self, old: &[u8], new: &[u8]) -> Result<(), KeyStoreError> {
            match self.after {
                AfterReplace::Old => {}
                AfterReplace::UnconfirmedOld => return Ok(()),
                AfterReplace::ChangedThird => {
                    self.inner.replace(old, &other_list().encode().unwrap())?;
                    return Err(KeyStoreError::Changed);
                }
                AfterReplace::New => self.inner.replace(old, new)?,
                AfterReplace::Missing => self.inner.delete()?,
                AfterReplace::Unreadable => self.inner.fail_next_load(KeyStoreError::Changed),
                AfterReplace::Third => {
                    self.inner.replace(old, &other_list().encode().unwrap())?;
                    return Ok(());
                }
                AfterReplace::ReadbackFails => {
                    self.inner.replace(old, new)?;
                    self.inner.fail_next_load(KeyStoreError::Changed);
                    return Ok(());
                }
            }
            Err(KeyStoreError::Unavailable("fixture".into()))
        }

        fn delete(&self) -> Result<(), KeyStoreError> {
            self.inner.delete()
        }
    }

    fn failing(f: &Fixture, after: AfterReplace) -> Vault {
        let keys = Arc::new(FailingReplace { inner: f.keys.clone(), after });
        match f.open_with(keys).unwrap() {
            OpenOutcome::Ready(v) => v,
            _ => panic!("expected ready"),
        }
    }

    #[test]
    fn failed_replace_is_classified_by_reread() {
        for after in [
            AfterReplace::Old,
            AfterReplace::New,
            AfterReplace::Missing,
            AfterReplace::Unreadable,
            AfterReplace::Third,
            AfterReplace::ReadbackFails,
            AfterReplace::UnconfirmedOld,
            AfterReplace::ChangedThird,
        ] {
            let (f, _, old) = seeded_fixture();
            let mut v = failing(&f, after);
            let p = prepared(&v, None);
            let result = switch(&mut v, &p);
            match after {
                AfterReplace::Old => {
                    assert!(matches!(result, Err(VaultError::KeyStoreUnavailable(_))));
                    assert_eq!(v.root_key_id(), old);
                    assert_secret(&v);
                }
                AfterReplace::UnconfirmedOld => {
                    assert!(matches!(result, Err(VaultError::KeyStoreUnconfirmed)));
                    assert_eq!(v.root_key_id(), old);
                    assert_secret(&v);
                }
                AfterReplace::New | AfterReplace::ReadbackFails => {
                    result.unwrap();
                    assert_eq!(v.root_key_id(), root_key_id(&new_root()));
                    assert_secret(&v);
                }
                _ => {
                    assert!(matches!(result, Err(VaultError::RootChangeInterrupted)));
                    assert!(v.needs_restart());
                    assert!(f.file(ROOT_TMP).exists());
                    continue;
                }
            }
            assert!(!v.needs_restart());
            assert!(!f.file(ROOT_TMP).exists());
        }
    }

    #[test]
    fn failed_password_write_is_classified_by_reread() {
        for after in [AfterReplace::Old, AfterReplace::New, AfterReplace::Missing, AfterReplace::Unreadable] {
            for (from, to) in [(None, Some(&b"pw"[..])), (Some(&b"pw"[..]), None)] {
                let (f, ..) = seeded_fixture();
                protect(&f.ready(), Unlock::Stored, from).unwrap();
                let chain = failing(&f, after).keychain();
                let unlocked = chain.unlock(from.map_or(Unlock::Stored, Unlock::Password)).unwrap();
                let result = chain.protect(&unlocked, small(to));
                match after {
                    AfterReplace::New => {
                        result.unwrap();
                        assert_secret(&reopened(&f, to));
                    }
                    AfterReplace::Old => assert!(matches!(result, Err(VaultError::KeyStoreUnavailable(_)))),
                    _ => assert!(matches!(result, Err(VaultError::KeyStoreUnconfirmed))),
                }
            }
        }
    }

    #[test]
    fn needs_restart_refuses_reads_unlock_and_writes() {
        let (f, old, _) = seeded_fixture();
        let mut v = failing(&f, AfterReplace::Unreadable);
        let chain = v.keychain();
        let prior = chain.prepare(&chain.unlock(Unlock::Stored).unwrap(), None).unwrap();
        let p = prepared(&v, None);
        assert!(matches!(switch(&mut v, &p), Err(VaultError::RootChangeInterrupted)));
        assert!(v.needs_restart() && v.is_locked());
        assert!(matches!(v.set_key(&old), Err(VaultError::RootChangeInterrupted)));
        assert!(matches!(chain.unlock(Unlock::Stored), Err(VaultError::RootChangeInterrupted)));
        assert!(matches!(chain.write(&prior), Err(VaultError::RootChangeInterrupted)));
        assert!(matches!(v.list_commands(), Err(VaultError::RootChangeInterrupted)));
        assert!(matches!(v.clear_commands(), Err(VaultError::RootChangeInterrupted)));
        assert!(matches!(v.list_keys(), Err(KeyError::Vault(VaultError::RootChangeInterrupted))));
        assert!(matches!(v.list_connections(), Err(ConnectionError::Vault(VaultError::RootChangeInterrupted))));
        assert!(matches!(v.export_backup(b""), Err(VaultError::RootChangeInterrupted)));
        assert!(matches!(switch(&mut v, &p), Err(VaultError::RootChangeInterrupted)));
        assert!(f.file(ROOT_TMP).exists());
    }

    #[test]
    fn prepared_root_uses_the_unlock_snapshot_and_preserves_protection() {
        use sha2::{Digest, Sha256};
        let f = Fixture::new();
        let v = f.ready();
        let chain = v.keychain();
        let unlocked = chain.unlock(Unlock::Stored).unwrap();
        let expected: [u8; 32] = Sha256::digest(&*Zeroizing::new(f.keys.contents().unwrap())).into();
        chain.protect(&unlocked, small(Some(b"pw"))).unwrap();
        let p = chain.prepare_root(&unlocked, &new_root(), None).unwrap();
        assert_eq!(p.old_list_digest, expected);
        let protected = chain.unlock(Unlock::Password(b"pw")).unwrap();
        assert!(matches!(chain.prepare_root(&protected, &new_root(), None), Err(VaultError::Mismatch)));
        assert!(matches!(
            chain.prepare_root(&protected, &new_root(), small(Some(b"wrong"))),
            Err(VaultError::WrongPassword)
        ));
    }

    #[test]
    fn staged_restore_at_the_commit_gate_preserves_the_original_vault() {
        let (f, old, _) = seeded_fixture();
        let mut v = f.ready();
        let p = prepared(&v, None);
        fs::create_dir(f.file(restore::STAGE_DIR)).unwrap();
        let refused = switch(&mut v, &p);
        assert!(matches!(refused, Err(VaultError::RestoreStaged)));
        assert_eq!(root_key_id(&root_of(&v)), root_key_id(&old));
        assert_secret(&v);
        assert!(!f.file(ROOT_TMP).exists());
    }

    #[test]
    fn missing_main_database_uses_or_archives_the_remaining_snapshot() {
        for action in ["finish", "recover", "reset"] {
            let (f, _) = crash(Step::OldClosed);
            fs::remove_file(f.file(DB_FILE)).unwrap();
            if action == "finish" {
                let v = f.ready();
                assert_eq!(v.root_key_id(), root_key_id(&new_root()));
                assert_secret(&v);
            } else {
                f.keys.delete().unwrap();
                if action == "recover" {
                    let orphan = f.orphaned();
                    assert!(orphan.matches(&new_root()));
                    assert_secret(&orphan.recover(&new_root(), None).unwrap());
                    assert_secret(&f.ready());
                } else {
                    let v = f.orphaned().reset(None).unwrap();
                    assert!(v.get_secret("host", "h1", "password").unwrap().is_none());
                    let archives = f.orphans();
                    assert_eq!(archives.len(), 1);
                    let archived = Store::open_at(&archives[0]).unwrap();
                    assert_eq!(archived.meta().unwrap().root_key_id, root_key_id(&new_root()));
                    assert!(archived.get_secret("host", "h1", "password").unwrap().is_some());
                }
            }
            assert!(!f.file(ROOT_TMP).exists(), "{action}");
        }
    }

    #[test]
    fn reset_with_two_candidates_discards_the_root_snapshot() {
        let (f, old) = crash(Step::KeychainReplaced);
        f.keys.delete().unwrap();
        let v = f.orphaned().reset(None).unwrap();
        assert!(v.root_key_id() != root_key_id(&old) && v.root_key_id() != root_key_id(&new_root()));
        assert!(v.get_secret("host", "h1", "password").unwrap().is_none());
        assert!(!f.file(ROOT_TMP).exists());
    }

    #[test]
    fn root_switch_failures_preserve_the_old_vault_or_reopen_the_committed_one() {
        for step in [Step::SyncTmpFile, Step::SyncTmpDir, Step::OldClosed, Step::Renamed, Step::Installed] {
            let (f, _, old) = seeded_fixture();
            let mut v = f.ready();
            let chain = v.keychain();
            let old_bytes = Zeroizing::new(f.keys.contents().unwrap());
            let p = prepared(&v, None);
            FAIL.set(Some(step));
            let result = switch(&mut v, &p);
            FAIL.set(None);
            let committed = matches!(step, Step::OldClosed | Step::Renamed | Step::Installed);
            if committed {
                assert!(matches!(result, Err(VaultError::RootChangeInterrupted)), "{step:?}");
                assert!(v.needs_restart() && v.is_locked());
                assert!(matches!(chain.protection(), Err(VaultError::RootChangeInterrupted)));
            } else {
                assert!(matches!(result, Err(VaultError::Store(StoreError::Io(_)))), "{step:?}");
                assert!(Zeroizing::new(f.keys.contents().unwrap()).as_slice() == old_bytes.as_slice());
                assert!(!v.needs_restart());
                assert!(!f.file(ROOT_TMP).exists());
                assert_secret(&v);
            }
            drop(v);
            let ready = f.ready();
            assert_eq!(ready.root_key_id(), if committed { root_key_id(&new_root()) } else { old }, "{step:?}");
            assert_secret(&ready);
            if !committed {
                assert!(!f.file(ROOT_TMP).exists());
            }
        }
    }

    #[test]
    fn unreadable_optional_candidate_still_offers_main_recovery() {
        let (f, old, _) = seeded_fixture();
        f.keys.delete().unwrap();
        fs::create_dir(f.file(ROOT_TMP)).unwrap();
        let orphan = f.orphaned();
        assert!(orphan.matches(&old));
        let recovered = orphan.recover(&old, None).unwrap();
        assert_secret(&recovered);
        drop(recovered);
        assert_secret(&f.ready());
        assert!(f.file(ROOT_TMP).is_dir());
        fs::remove_dir(f.file(ROOT_TMP)).unwrap();
        fs::write(f.file(ROOT_TMP), b"leftover").unwrap();
        assert_secret(&f.ready());
        assert!(!f.file(ROOT_TMP).exists());
    }

    #[test]
    fn candidate_identity_is_checked_before_recovery_creates_the_item() {
        let (f, old) = crash(Step::KeychainReplaced);
        f.keys.delete().unwrap();
        let orphan = f.orphaned();
        Connection::open(f.file(ROOT_TMP))
            .unwrap()
            .execute("UPDATE meta SET value = zeroblob(16) WHERE key = 'vault_id'", [])
            .unwrap();
        assert!(matches!(orphan.recover(&new_root(), None), Err(VaultError::Mismatch)));
        assert!(f.keys.load().unwrap().is_none());
        assert!(f.file(ROOT_TMP).exists());
        assert_secret(&f.orphaned().recover(&old, None).unwrap());
    }

    #[test]
    fn selecting_candidate_preserves_both_databases_if_item_reappears() {
        let (f, old) = crash(Step::KeychainReplaced);
        f.keys.delete().unwrap();
        let orphan = f.orphaned();
        let item = SlotList::new_direct(orphan.meta.as_ref().unwrap().vault_id, old.clone()).encode().unwrap();
        f.keys.create(&item).unwrap();
        assert!(matches!(orphan.recover(&new_root(), None), Err(VaultError::RootReappeared)));
        assert!(f.file(ROOT_TMP).exists());
        assert_eq!(f.ready().root_key_id(), root_key_id(&old));
    }

    #[test]
    fn switch_discards_snapshot_on_corrupt_ciphertext() {
        let (f, old, _) = seeded_fixture();
        let mut v = f.ready();
        let p = prepared(&v, None);
        assert_secret(&v);
        v.store.conn.execute_batch("INSERT INTO commands (id, line) VALUES ('bad', x'ff')").unwrap();
        assert!(matches!(switch(&mut v, &p), Err(VaultError::Store(StoreError::Crypto(_)))));
        assert_eq!(root_key_id(&root_of(&v)), root_key_id(&old));
        assert!(!f.file(ROOT_TMP).exists());
        assert!(!v.needs_restart());
    }

    #[test]
    fn installed_snapshot_removes_previous_ciphertext_and_requires_new_words() {
        let f = Fixture::new();
        let (previous, _) = seeded(&f);
        let mut v = f.ready();
        let p = prepared(&v, None);
        let old = v.store.get_secret("host", "h1", "password").unwrap().unwrap();
        switch(&mut v, &p).unwrap();
        assert_secret(&v);
        drop(v);
        let file = fs::read(f.file(DB_FILE)).unwrap();
        assert!(!file.windows(old.len()).any(|w| w == old));
        f.keys.delete().unwrap();
        let orphan = f.orphaned();
        assert!(!orphan.matches(&previous));
        let v = orphan.recover(&recovery::parse(recovery::words(&new_root()).as_str()).unwrap(), None).unwrap();
        assert_secret(&v);
    }

    struct FileKeys(PathBuf);

    impl KeyStore for FileKeys {
        fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
            match fs::read(&self.0) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(KeyStoreError::Unavailable("read fixture".into())),
            }
        }

        fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
            let mut file = fs::File::create_new(&self.0).map_err(|_| KeyStoreError::Exists)?;
            file.write_all(bytes).unwrap();
            file.sync_all().unwrap();
            Ok(())
        }

        fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
            if self.load()?.map(Zeroizing::new).as_deref().map(Vec::as_slice) != Some(expected) {
                return Err(KeyStoreError::Changed);
            }
            let tmp = self.0.with_extension("next");
            fs::write(&tmp, bytes).unwrap();
            fs::rename(tmp, &self.0).unwrap();
            Ok(())
        }

        fn delete(&self) -> Result<(), KeyStoreError> {
            fs::remove_file(&self.0).unwrap();
            Ok(())
        }
    }

    fn crash(step: Step) -> (Fixture<FileKeys>, RootKey) {
        let f = Fixture::with_keys(|path| FileKeys(path.join("test-item")));
        let (old, _) = seeded(&f);
        abort_at(step, "vault::open::tests::root_change::each_fault_point_reopens_consistently", &f.path);
        (f, old)
    }

    #[test]
    fn change_root_crash_after_tmp_recovers() {
        let (f, old) = crash(Step::TmpReady);
        assert!(f.file(ROOT_TMP).exists());
        let v = f.ready();
        assert_eq!(v.root_key_id(), root_key_id(&old));
        assert_eq!(v.store.meta().unwrap().root_key_id, v.root_key_id());
        assert_secret(&v);
        assert!(!f.file(ROOT_TMP).exists());
    }

    #[test]
    fn each_fault_point_reopens_consistently() {
        if std::env::var_os("ROKAN_TEST_ROOT_STEP").is_some() {
            let path = std::env::current_dir().unwrap();
            let keys = Arc::new(FileKeys(path.join("test-item")));
            let OpenOutcome::Ready(mut v) = Vault::open(DataDir::open(&path).unwrap(), keys).unwrap() else {
                panic!("expected ready")
            };
            let p = prepared(&v, None);
            switch(&mut v, &p).unwrap();
            panic!("missed fault point");
        }
        for step in [
            Step::TmpBuilt,
            Step::TmpReady,
            Step::KeychainReplaced,
            Step::OldClosed,
            Step::Renamed,
            Step::Installed,
        ] {
            let (f, old) = crash(step);
            let v = f.ready();
            let committed = !matches!(step, Step::TmpBuilt | Step::TmpReady);
            let expected = if committed { new_root() } else { old };
            assert_eq!(v.root_key_id(), root_key_id(&expected));
            assert_eq!(v.store.meta().unwrap().root_key_id, v.root_key_id());
            assert_secret(&v);
            assert!(!f.file(ROOT_TMP).exists());
        }
    }

    #[tokio::test]
    async fn changed_protection_after_keychain_loss_allows_recovery_and_refuses_stale_unlock() {
        let (f, old, _) = seeded_fixture();
        let vault = f.ready();
        let kc = vault.keychain();
        let unlocked = kc.unlock(Unlock::Stored).unwrap();
        drop(vault);
        f.keys.delete().unwrap();
        let root = recovery::parse(recovery::words(&old).as_str()).unwrap();
        let recovered = f.orphaned().recover(&root, small(Some(b"pw"))).unwrap();
        assert_secret(&recovered);
        drop(recovered);
        let vault = Arc::new(std::sync::Mutex::new(unlocked_with(&f, b"pw")));
        let manager = f.manager(vault.clone());
        assert!(matches!(
            manager.change_root(&unlocked, &new_root(), None),
            Err(ManagerError::Profile(ConnectionError::Vault(VaultError::KeyStoreChanged)))
        ));
        assert_secret(&vault.lock().unwrap());
    }

    #[tokio::test]
    async fn changed_protection_after_replace_reopens_old_vault() {
        let (f, old, _) = seeded_fixture();
        let vault = f.ready();
        let third = list_for(&*f.keys, vault.vault_id(), &old, small(Some(b"pw"))).unwrap().encode().unwrap();
        let unlocked = vault.keychain().unlock(Unlock::Stored).unwrap();
        let manager = f.manager(Arc::new(Mutex::new(vault)));
        FAIL.set(Some(Step::OldClosed));
        let result = manager.change_root(&unlocked, &new_root(), None);
        FAIL.set(None);
        assert!(matches!(
            result,
            Err(ManagerError::Profile(ConnectionError::Vault(VaultError::RootChangeInterrupted)))
        ));
        drop(manager);
        assert!(f.file(ROOT_TMP).exists());
        f.keys.replace(&f.keys.contents().unwrap(), &third).unwrap();
        let reopened = unlocked_with(&f, b"pw");
        assert_secret(&reopened);
        assert!(!f.file(ROOT_TMP).exists());
    }

    #[test]
    fn third_list_on_open_keeps_root_tmp() {
        let (f, _) = crash(Step::KeychainReplaced);
        f.keys.delete().unwrap();
        f.keys.create(&other_list().encode().unwrap()).unwrap();
        assert!(matches!(f.open(), Err(VaultError::Mismatch)));
        assert!(f.file(ROOT_TMP).exists());
        fs::remove_file(f.file(DB_FILE)).unwrap();
        assert!(matches!(f.open(), Err(VaultError::Mismatch)));
        assert!(!f.file(DB_FILE).exists());
        assert!(f.file(ROOT_TMP).exists());
    }

    #[test]
    fn missing_keychain_allows_recovery_with_words_on_either_side_of_replace() {
        for (step, replaced) in [(Step::KeychainReplaced, true), (Step::TmpReady, false)] {
            let (f, old) = crash(step);
            f.keys.delete().unwrap();
            let orphan = f.orphaned();
            let new = new_root();
            assert!(orphan.matches(&old) && orphan.matches(&new), "replaced={replaced}");
            let words = recovery::words(if replaced { &new } else { &old });
            let root = recovery::parse(words.as_str()).unwrap();
            let v = orphan.recover(&root, None).unwrap();
            assert_secret(&v);
            assert_eq!(v.root_key_id(), root_key_id(&root));
            if replaced {
                assert!(matches!(
                    v.keychain().unlock(Unlock::Recovery(recovery::words(&old).as_str())),
                    Err(VaultError::Recovery(RecoveryError::OtherVault))
                ));
                drop(v);
                assert_secret(&f.ready());
            }
            assert!(!f.file(ROOT_TMP).exists());
        }
    }
}

#[tokio::test]
async fn change_root_reencrypts_and_replaces_keychain() {
    let f = Fixture::new();
    let v = f.ready();
    let key = v.generate_ed25519("stored").unwrap();
    let private = v.private_key(key.id).unwrap();
    let conn = v.create_connection(draft("fixture", "host.example")).unwrap().id;
    v.set_connection_password(conn, Some("login")).unwrap();
    let old = v.keychain().unlock(Unlock::Stored).unwrap();
    let new = RootKey::generate().unwrap();
    f.manager(Arc::new(Mutex::new(v))).change_root(&old, &new, None).unwrap();
    let v = f.ready();
    assert_eq!(v.store.meta().unwrap().root_key_id, root_key_id(&new));
    assert_eq!(root_key_id(&root_of(&v)), root_key_id(&new));
    assert!(v.private_key(key.id).unwrap() == private);
    assert!(v.connection_password(conn).unwrap().unwrap().as_str() == "login");
    assert!(v.keychain().unlock(Unlock::Recovery(recovery::words(old.root()).as_str())).is_err());
}

#[tokio::test]
async fn change_root_with_password_keeps_password_slot() {
    let f = Fixture::new();
    let v = f.ready();
    protect(&v, Unlock::Stored, Some(b"pw")).unwrap();
    let old = v.keychain().unlock(Unlock::Password(b"pw")).unwrap();
    assert_eq!(old.password_params, Some(TEST_PARAMS));
    let new = RootKey::generate().unwrap();
    f.manager(Arc::new(Mutex::new(v))).change_root(&old, &new, small(Some(b"pw"))).unwrap();
    assert_eq!(unlocked_with(&f, b"pw").root_key_id(), root_key_id(&new));
}

#[test]
fn empty_backup_uses_cached_key_until_lock() {
    let f = Fixture::new();
    let mut vault = f.ready();
    let file = vault.export_backup(b"{}").unwrap();
    assert!(file.len() < 16 * 1024, "{} bytes", file.len());
    let opened = backup::open(&derive_key(&root_of(&vault), &Purpose::Backup), &file).unwrap();
    assert_eq!(opened.prefs.as_slice(), b"{}");
    assert!(opened.snapshot.starts_with(b"SQLite format 3\0"));
    let root = root_of(&vault);
    f.keys.delete().unwrap();
    let file = vault.export_backup(b"{}").unwrap();
    let opened = backup::open(&derive_key(&root, &Purpose::Backup), &file).unwrap();
    assert_eq!(&opened.prefs[..], b"{}");
    assert!(vault.backup_key.is_some());
    vault.clear_key();
    assert!(vault.backup_key.is_none());
    assert!(matches!(vault.export_backup(b""), Err(VaultError::Locked)));
}
