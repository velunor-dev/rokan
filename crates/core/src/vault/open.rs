//! Reconcile the credential database, recovery snapshots and keychain slot list.
//!
//! Decode the keychain first. Match both vault and root ids, preferring the live DB,
//! then the root snapshot, then the reset snapshot. Never initialize over a recovery
//! candidate. Without a live DB a reset snapshot may be the only copy after archival.
//! Preserve it on transient errors and unknown formats. Close for rename to drain WAL.
//! Declare the store before DataDir so it closes before releasing the directory lock.
//!
//! Init, reset and orphan recovery must create and read back the item, never overwrite
//! a reappearing one. Stage reset before creation and archive only after confirmation.
//! A store that only takes a password never initializes on open: the caller asks for one, then calls `create`.
//! Recovery words select a readable database by root id. Confirm
//! the item before discarding the alternative. Password slots reopen locked.
//! Install the public audit recipient before publishing keys. Lock leaves that
//! recipient usable. Keep key bytes out of errors and Debug output.
//!
//! For a root change, sync the re-encrypted snapshot and directory before replacing
//! the exact item from unlock (see keychain.rs). Replacement alone commits the change.
//! An ambiguous outcome or failed installation fences vault and keychain handles until
//! restart. Startup retries cleanup once the installed database matches.
//! shortcut: replacement and confirmation hold the vault mutex, revisit if keychain latency
//! requires a cancellable commit protocol.
//! shortcut: root change deliberately creates no archive that the retired root could open,
//! revisit if rollback becomes a product requirement.
//!
//! Callers switch through [`crate::ssh::ConnectionManager::change_root`].
//! ```compile_fail,E0624
//! use rokan_core::vault::{kdf::RootKey, keychain::PreparedRoot, open::Vault};
//! fn raw_switch(vault: &mut Vault, root: &RootKey, prepared: &PreparedRoot) {
//!     vault.change_root(root, prepared).unwrap();
//! }
//! ```

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;
use zeroize::Zeroizing;

use super::backup::{self, BackupError, Header};
use super::envelope::{EnvelopeError, FORMAT_VERSION};
use super::kdf::{Purpose, RootKey, derive_key, root_key_id};
use super::keychain::{Keychain, PreparedRoot, list_for};
use super::password::Params;
use super::recovery::RecoveryError;
use super::restore;
use super::slots::{SlotError, SlotList};
use crate::datadir::{DB_FILE, DataDir, RESET_TMP, ROOT_TMP, TempDb};
use crate::keystore::{KeyStore, KeyStoreError};
use crate::local_fs::{rename_durable, sync_dir, sync_file};
use crate::store::{Meta, Store, StoreError};

pub struct Vault {
    pub(crate) store: Store,
    pub(super) dir: DataDir,
    pub(super) vault_id: Uuid,
    pub(super) vault_key: Option<Zeroizing<[u8; 32]>>,
    backup_key: Option<Zeroizing<[u8; 32]>>,
    keychain: Keychain,
}

#[derive(Debug)]
pub enum OpenOutcome {
    Ready(Vault),
    RootMissing(OrphanedVault),
    PasswordNeeded(DataDir),
}

pub struct OrphanedVault {
    pub(super) store: Store,
    dir: DataDir,
    keystore: Arc<dyn KeyStore>,
    pub(super) meta: Option<Meta>,
    root_tmp: Option<Box<Meta>>,
    primary_is_tmp: bool,
}

#[derive(Debug)]
pub enum VaultError {
    KeyStoreUnavailable(String),
    KeyStoreSystemUnavailable(i32),
    KeyStoreRejected(String),
    RootChangeInterrupted,
    KeyStoreChanged,
    KeyStoreUnconfirmed,
    Slots(SlotError),
    Mismatch,
    RootReappeared,
    RecoveryNeeded,
    UnsupportedFormat(u16),
    Store(StoreError),
    Crypto(EnvelopeError),
    Rng,
    WrongPassword,
    Locked,
    Recovery(RecoveryError),
    NotRecoverable,
    Backup(BackupError),
    RestoreItemMissing,
    RestoreStaged,
    PasswordRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    ItemCreated,
    InitBuilt,
    InitInstalled,
    TmpBuilt,
    SyncTmpFile,
    SyncTmpDir,
    TmpReady,
    KeychainReplaced,
    OldClosed,
    Renamed,
    Installed,
}

impl Vault {
    pub(crate) fn change_root(&mut self, new_root: &RootKey, prepared: &PreparedRoot) -> Result<(), VaultError> {
        self.key()?;
        let slots = SlotList::decode(&prepared.list)?;
        if slots.vault_id != self.vault_id || slots.root_key_id != root_key_id(new_root) || slots.root_key_id == self.root_key_id() {
            return Err(VaultError::Mismatch);
        }
        if slots.password_slot().is_none() {
            slots.direct_root()?;
        }
        if let Err(error) = self.prepare_root_db(new_root) {
            Store::remove_temp(&self.dir, TempDb::Root)?;
            return Err(error);
        }
        match self
            .keychain
            .replace_root(prepared, slots.password_slot().is_some(), || reached(Step::KeychainReplaced))
        {
            Ok(()) => {}
            Err(VaultError::RootChangeInterrupted) => return Err(self.interrupt()),
            Err(error) => {
                Store::remove_temp(&self.dir, TempDb::Root)?;
                return Err(error);
            }
        }
        self.install_root_db(new_root).map_err(|_| self.interrupt())
    }

    fn prepare_root_db(&self, new_root: &RootKey) -> Result<(), VaultError> {
        let path = Store::remove_temp(&self.dir, TempDb::Root)?;
        self.store.snapshot_to(&path)?;
        let mut tmp = Store::open_at(&path)?;
        reached(Step::TmpBuilt)?;
        let tx = tmp.conn.transaction()?;
        crate::store::reencrypt(&tx, self.vault_id, self.key()?, &derive_key(new_root, &Purpose::Vault))?;
        if tx.execute("UPDATE meta SET value = ?1 WHERE key = 'root_key_id'", [root_key_id(new_root)])? != 1 {
            return Err(StoreError::Malformed.into());
        }
        tx.commit()?;
        tmp.vacuum()?;
        tmp.close_for_rename()?;
        sync_root_tmp(&self.dir)?;
        if self.restore_staged()? {
            return Err(VaultError::RestoreStaged);
        }
        Ok(())
    }

    fn install_root_db(&mut self, new_root: &RootKey) -> Result<(), VaultError> {
        let placeholder = Store {
            conn: rusqlite::Connection::open_in_memory()?,
            reach: Default::default(),
        };
        std::mem::replace(&mut self.store, placeholder).close_for_rename()?;
        reached(Step::OldClosed)?;
        install_root(&self.dir)?;
        self.store = Store::open_at(&self.dir.path().join(DB_FILE))?;
        self.keychain = self.keychain.with_root(root_key_id(new_root));
        self.set_key(new_root)?;
        reached(Step::Installed)
    }

    fn interrupt(&mut self) -> VaultError {
        self.keychain.interrupt();
        self.clear_key();
        VaultError::RootChangeInterrupted
    }

    pub fn needs_restart(&self) -> bool {
        self.keychain.ensure_active().is_err()
    }

    pub(crate) fn active_store(&self) -> Result<&Store, VaultError> {
        self.keychain.ensure_active()?;
        Ok(&self.store)
    }

    pub fn open(dir: DataDir, keystore: Arc<dyn KeyStore>) -> Result<OpenOutcome, VaultError> {
        let list = keystore.load()?.map(Zeroizing::new).map(|bytes| SlotList::decode(&bytes)).transpose()?;
        let Some(list) = list else {
            let main = open_db(&dir)?;
            let candidate = temp_vault(&dir, TempDb::Root);
            if let Some((store, meta)) = main {
                let root_tmp = candidate.ok().flatten().map(|(_, meta)| Box::new(meta));
                return Ok(OpenOutcome::RootMissing(OrphanedVault {
                    store,
                    dir,
                    keystore,
                    meta,
                    root_tmp,
                    primary_is_tmp: false,
                }));
            }
            if let Some((store, meta)) = candidate? {
                return Ok(OpenOutcome::RootMissing(OrphanedVault {
                    store,
                    dir,
                    keystore,
                    meta: Some(meta),
                    root_tmp: None,
                    primary_is_tmp: true,
                }));
            }
            refuse_leftovers(&dir)?;
            if keystore.password_only() {
                return Ok(OpenOutcome::PasswordNeeded(dir));
            }
            return Vault::initialize(dir, keystore, None).map(OpenOutcome::Ready);
        };
        let root = match list.password_slot() {
            Some(_) => None,
            None => Some(list.direct_root()?),
        };
        let main = open_db(&dir)?;
        if main.as_ref().and_then(|(_, meta)| meta.as_ref()).is_some_and(|meta| same_vault(meta, &list)) {
            discard_leftover_root(&dir);
        } else if let Some(tmp) = matching_tmp(&dir, TempDb::Root, &list)? {
            tmp.close_for_rename()?;
            if let Some((store, _)) = main {
                store.close_for_rename()?;
            }
            install_root(&dir)?;
        } else if let Some(tmp) = matching_tmp(&dir, TempDb::Reset, &list)? {
            tmp.close_for_rename()?;
            if let Some((store, _)) = main {
                orphan_db(&dir, store)?;
            }
            install_reset(&dir)?;
            discard_leftover_root(&dir);
        } else {
            match main {
                Some((_, None)) => return Err(StoreError::Malformed.into()),
                Some(_) => {
                    Store::remove_temp(&dir, TempDb::Reset)?;
                    return Err(VaultError::Mismatch);
                }
                None if dir.path().join(ROOT_TMP).try_exists().map_err(StoreError::Io)? => return Err(VaultError::Mismatch),
                None if reset_tmp_exists(&dir)? => return Err(VaultError::RecoveryNeeded),
                None => build_db(&dir, &list)?,
            }
        }
        Vault::ready(dir, &list, root.as_ref(), keystore).map(OpenOutcome::Ready)
    }

    pub fn create(dir: DataDir, keystore: Arc<dyn KeyStore>, password: (&[u8], Params)) -> Result<Vault, VaultError> {
        if dir.path().join(DB_FILE).try_exists().map_err(StoreError::Io)? {
            return Err(VaultError::RecoveryNeeded);
        }
        refuse_leftovers(&dir)?;
        Vault::initialize(dir, keystore, Some(password))
    }

    fn initialize(dir: DataDir, keystore: Arc<dyn KeyStore>, password: Option<(&[u8], Params)>) -> Result<Vault, VaultError> {
        let (list, root) = new_slots(&*keystore, password)?;
        Store::remove_temp(&dir, TempDb::Init)?;
        write_keychain(&*keystore, &list)?;
        reached(Step::ItemCreated)?;
        build_db(&dir, &list)?;
        Vault::ready(dir, &list, Some(&root), keystore)
    }

    pub fn vault_id(&self) -> Uuid {
        self.vault_id
    }

    pub fn root_key_id(&self) -> [u8; 16] {
        self.keychain.root_key_id()
    }

    pub fn keychain(&self) -> Keychain {
        self.keychain.clone()
    }

    pub fn is_locked(&self) -> bool {
        self.vault_key.is_none()
    }

    pub fn clear_key(&mut self) {
        self.vault_key = None;
        self.backup_key = None;
    }

    pub fn set_key(&mut self, root: &RootKey) -> Result<(), VaultError> {
        self.install_keys(root)
    }

    pub(crate) fn install_keys(&mut self, root: &RootKey) -> Result<(), VaultError> {
        self.keychain.check(root)?;
        self.clear_key();
        let key = derive_key(root, &Purpose::Vault);
        crate::audit::install_public(&self.store.conn, self.vault_id, &key)?;
        self.vault_key = Some(key);
        self.backup_key = Some(derive_key(root, &Purpose::Backup));
        Ok(())
    }

    pub fn export_backup(&self, prefs: &[u8]) -> Result<Vec<u8>, VaultError> {
        self.keychain.ensure_active()?;
        let key = self.backup_key.as_deref().ok_or(VaultError::Locked)?;
        let device = crate::cloud::device_id(self.dir.path()).map_err(StoreError::Io)?;
        self.store.conn.execute(
            "INSERT INTO meta(key,value) VALUES('device_id',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value!=excluded.value",
            [device.as_bytes()],
        )?;
        let snapshot = restore::snapshot(self.dir.path(), &self.store)?;
        let header = Header {
            vault_id: self.vault_id,
            root_key_id: self.root_key_id(),
            created: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
        };
        Ok(backup::seal(key, &header, prefs, &snapshot)?)
    }

    pub(crate) fn key(&self) -> Result<&[u8; 32], VaultError> {
        self.keychain.ensure_active()?;
        self.vault_key.as_deref().ok_or(VaultError::Locked)
    }

    fn ready(dir: DataDir, list: &SlotList, root: Option<&RootKey>, keystore: Arc<dyn KeyStore>) -> Result<Vault, VaultError> {
        let mut vault = Vault::over(Store::open_at(&dir.path().join(DB_FILE))?, dir, list, keystore);
        if let Some(root) = root {
            vault.set_key(root)?;
        }
        Ok(vault)
    }

    fn over(store: Store, dir: DataDir, list: &SlotList, keystore: Arc<dyn KeyStore>) -> Vault {
        let db = dir.path().join(DB_FILE);
        Vault {
            store,
            dir,
            vault_id: list.vault_id,
            vault_key: None,
            backup_key: None,
            keychain: Keychain::new(keystore, db, list.vault_id, list.root_key_id),
        }
    }
}

impl OrphanedVault {
    pub fn reset(mut self, password: Option<(&[u8], Params)>) -> Result<Vault, VaultError> {
        let (list, root) = new_slots(&*self.keystore, password)?;
        if self.primary_is_tmp {
            self.store.close_for_rename()?;
            install_root(&self.dir)?;
            self.store = Store::open_at(&self.dir.path().join(DB_FILE))?;
        }
        prepare_reset(&self.dir, &self.store, &list)?;
        write_keychain(&*self.keystore, &list)?;
        orphan_db(&self.dir, self.store)?;
        install_reset(&self.dir)?;
        discard_leftover_root(&self.dir);
        Vault::ready(self.dir, &list, Some(&root), self.keystore)
    }

    pub fn recoverable(&self) -> bool {
        self.meta.is_some() || self.root_tmp.is_some()
    }

    fn matching_meta(&self, root: &RootKey) -> Option<(&Meta, bool)> {
        let id = root_key_id(root);
        self.meta
            .as_ref()
            .filter(|meta| meta.root_key_id == id)
            .map(|meta| (meta, self.primary_is_tmp))
            .or_else(|| self.root_tmp.as_deref().filter(|meta| meta.root_key_id == id).map(|meta| (meta, true)))
    }

    pub fn matches(&self, root: &RootKey) -> bool {
        self.matching_meta(root).is_some()
    }

    pub fn recover(self, root: &RootKey, password: Option<(&[u8], Params)>) -> Result<Vault, VaultError> {
        if !self.recoverable() {
            return Err(VaultError::NotRecoverable);
        }
        let (meta, install_tmp) = self.matching_meta(root).ok_or(RecoveryError::OtherVault)?;
        let list = list_for(&*self.keystore, meta.vault_id, root, password)?;
        let store = if install_tmp && !self.primary_is_tmp {
            self.store.close_for_rename()?;
            Store::open_at(&self.dir.path().join(ROOT_TMP))?
        } else {
            self.store
        };
        if !same_vault(&store.meta()?, &list) {
            return Err(VaultError::Mismatch);
        }
        let mut vault = Vault::over(store, self.dir, &list, self.keystore.clone());
        vault.set_key(root)?;
        vault.save_cloud_session(None)?;
        if install_tmp {
            vault.store.vacuum()?;
            vault.store.close_for_rename()?;
            sync_root_tmp(&vault.dir)?;
            write_keychain(&*self.keystore, &list)?;
            install_root(&vault.dir)?;
            vault.store = Store::open_at(&vault.dir.path().join(DB_FILE))?;
        } else {
            write_keychain(&*self.keystore, &list)?;
            discard_leftover_root(&vault.dir);
        }
        Ok(vault)
    }
}

fn new_slots(keystore: &dyn KeyStore, password: Option<(&[u8], Params)>) -> Result<(SlotList, RootKey), VaultError> {
    let root = RootKey::generate().map_err(|_| VaultError::Rng)?;
    Ok((list_for(keystore, random_uuid()?, &root, password)?, root))
}

pub fn random_uuid() -> Result<Uuid, VaultError> {
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(|_| VaultError::Rng)?;
    Ok(uuid::Builder::from_random_bytes(id).into_uuid())
}

fn meta_of(list: &SlotList) -> Meta {
    Meta {
        format_version: FORMAT_VERSION,
        vault_id: list.vault_id,
        root_key_id: list.root_key_id,
    }
}

fn same_vault(meta: &Meta, list: &SlotList) -> bool {
    meta.vault_id == list.vault_id && meta.root_key_id == list.root_key_id
}

fn open_db(dir: &DataDir) -> Result<Option<(Store, Option<Meta>)>, VaultError> {
    let Some(store) = Store::open(dir)? else {
        return Ok(None);
    };
    let meta = match store.meta() {
        Ok(meta) => Some(meta),
        Err(StoreError::Malformed) => None,
        Err(e) => return Err(e.into()),
    };
    Ok(Some((store, meta)))
}

fn write_keychain(keystore: &dyn KeyStore, list: &SlotList) -> Result<(), VaultError> {
    let bytes = list.encode()?;
    keystore.create(&bytes)?;
    read_back(keystore, &bytes)
}

pub(super) fn read_back(keystore: &dyn KeyStore, written: &[u8]) -> Result<(), VaultError> {
    let read = keystore.load().map_err(|_| VaultError::KeyStoreUnconfirmed)?.map(Zeroizing::new);
    if read.as_deref().map(Vec::as_slice) != Some(written) {
        return Err(VaultError::KeyStoreUnconfirmed);
    }
    Ok(())
}

fn build_db(dir: &DataDir, list: &SlotList) -> Result<(), VaultError> {
    Store::create_atomic(dir, TempDb::Init, &meta_of(list))?;
    reached(Step::InitBuilt)?;
    rename_durable(&dir.path().join(TempDb::Init.file_name()), &dir.path().join(DB_FILE)).map_err(StoreError::Io)?;
    reached(Step::InitInstalled)
}

fn prepare_reset(dir: &DataDir, store: &Store, list: &SlotList) -> Result<(), VaultError> {
    let path = Store::remove_temp(dir, TempDb::Reset)?;
    store.snapshot_to(&path)?;
    let mut tmp = Store::open_at(&path)?;
    tmp.wipe_vault(&meta_of(list))?;
    tmp.close_for_rename()?;
    Ok(())
}

fn refuse_leftovers(dir: &DataDir) -> Result<(), VaultError> {
    if reset_tmp_exists(dir)? || dir.path().join(ROOT_TMP).try_exists().map_err(StoreError::Io)? {
        return Err(VaultError::RecoveryNeeded);
    }
    Ok(())
}

fn reset_tmp_exists(dir: &DataDir) -> Result<bool, VaultError> {
    Ok(dir.path().join(RESET_TMP).try_exists().map_err(StoreError::Io)?)
}

fn temp_vault(dir: &DataDir, name: TempDb) -> Result<Option<(Store, Meta)>, VaultError> {
    let path = dir.path().join(name.file_name());
    if !path.try_exists().map_err(StoreError::Io)? {
        return Ok(None);
    }
    match Store::open_at(&path).and_then(|tmp| Ok((tmp.meta()?, tmp))) {
        Ok((meta, tmp)) => Ok(Some((tmp, meta))),
        Err(e) if not_a_vault_db(&e) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn matching_tmp(dir: &DataDir, name: TempDb, list: &SlotList) -> Result<Option<Store>, VaultError> {
    Ok(temp_vault(dir, name)?.filter(|(_, meta)| same_vault(meta, list)).map(|(tmp, _)| tmp))
}

fn discard_leftover_root(dir: &DataDir) {
    let _ = Store::remove_temp(dir, TempDb::Root);
}

fn sync_root_tmp(dir: &DataDir) -> Result<(), VaultError> {
    let path = dir.path().join(ROOT_TMP);
    Store::check_sidecars(&path)?;
    io_at(Step::SyncTmpFile, || sync_file(&path)).map_err(StoreError::Io)?;
    io_at(Step::SyncTmpDir, || sync_dir(dir.path())).map_err(StoreError::Io)?;
    reached(Step::TmpReady)
}

fn install_root(dir: &DataDir) -> Result<(), VaultError> {
    let dst = dir.path().join(DB_FILE);
    Store::check_sidecars(&dir.path().join(ROOT_TMP))?;
    Store::check_sidecars(&dst)?;
    rename_durable(&dir.path().join(ROOT_TMP), &dst).map_err(StoreError::Io)?;
    reached(Step::Renamed)?;
    sync_dir(dir.path()).map_err(StoreError::Io)?;
    Ok(())
}

fn reached(step: Step) -> Result<(), VaultError> {
    io_at(step, || Ok(())).map_err(StoreError::Io)?;
    Ok(())
}

#[cfg(not(test))]
fn io_at(_: Step, operation: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    operation()
}

#[cfg(test)]
fn io_at(step: Step, operation: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if std::env::var("ROKAN_TEST_ROOT_STEP").is_ok_and(|fault| fault == format!("{step:?}")) {
        std::process::abort();
    }
    if tests::root_change::FAIL.get() == Some(step) {
        return Err(io::Error::other("root change fault"));
    }
    operation()
}

fn not_a_vault_db(e: &StoreError) -> bool {
    match e {
        StoreError::Malformed => true,
        StoreError::UnsupportedSchema(v) => *v < 1,
        StoreError::Sqlite(e) => matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt)
        ),
        _ => false,
    }
}

fn orphan_db(dir: &DataDir, store: Store) -> Result<(), VaultError> {
    store.close_for_rename()?;
    restore::archive(dir.path(), &dir.path().join(DB_FILE))
}

fn install_reset(dir: &DataDir) -> Result<(), VaultError> {
    rename_durable(&dir.path().join(RESET_TMP), &dir.path().join(DB_FILE)).map_err(StoreError::Io)?;
    Ok(())
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault").field("vault_id", &self.vault_id).finish_non_exhaustive()
    }
}

impl fmt::Debug for OrphanedVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrphanedVault").finish_non_exhaustive()
    }
}

impl From<KeyStoreError> for VaultError {
    fn from(e: KeyStoreError) -> Self {
        match e {
            KeyStoreError::Unavailable(m) => VaultError::KeyStoreUnavailable(m),
            KeyStoreError::SystemUnavailable(code) => VaultError::KeyStoreSystemUnavailable(code),
            KeyStoreError::Rejected(m) => VaultError::KeyStoreRejected(m),
            KeyStoreError::Exists => VaultError::RootReappeared,
            KeyStoreError::Changed => VaultError::KeyStoreChanged,
        }
    }
}

impl From<SlotError> for VaultError {
    fn from(e: SlotError) -> Self {
        VaultError::Slots(e)
    }
}

impl From<RecoveryError> for VaultError {
    fn from(e: RecoveryError) -> Self {
        VaultError::Recovery(e)
    }
}

impl From<rusqlite::Error> for VaultError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::from(e).into()
    }
}

impl From<StoreError> for VaultError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::UnsupportedFormat(v) => VaultError::UnsupportedFormat(v),
            e => VaultError::Store(e),
        }
    }
}

impl From<BackupError> for VaultError {
    fn from(e: BackupError) -> Self {
        VaultError::Backup(e)
    }
}

impl From<EnvelopeError> for VaultError {
    fn from(e: EnvelopeError) -> Self {
        VaultError::Crypto(e)
    }
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VaultError::KeyStoreUnavailable(m) => write!(f, "keychain unavailable: {m}"),
            VaultError::KeyStoreSystemUnavailable(code) => KeyStoreError::SystemUnavailable(*code).fmt(f),
            VaultError::KeyStoreRejected(m) => write!(f, "keychain access denied: {m}"),
            VaultError::KeyStoreChanged => f.write_str("keychain item changed since it was read"),
            VaultError::KeyStoreUnconfirmed => f.write_str("keychain item written but not confirmed; reopen to see which list it holds"),
            VaultError::Slots(e) => write!(f, "keychain slot list: {e}"),
            VaultError::Mismatch => f.write_str("database and keychain item belong to different vaults"),
            VaultError::RootReappeared => f.write_str("keychain item appeared before it could be written; reopen the vault"),
            VaultError::RecoveryNeeded => f.write_str("an interrupted reset left files that cannot be recovered automatically"),
            VaultError::UnsupportedFormat(v) => write!(f, "unsupported credential format version {v}"),
            VaultError::Store(e) => e.fmt(f),
            VaultError::Crypto(e) => e.fmt(f),
            VaultError::Rng => f.write_str("random source unavailable"),
            VaultError::WrongPassword => f.write_str("wrong password"),
            VaultError::Locked => f.write_str("vault is locked"),
            VaultError::Recovery(e) => e.fmt(f),
            VaultError::NotRecoverable => f.write_str("the database's vault identity is damaged; it cannot be recovered"),
            VaultError::Backup(e) => e.fmt(f),
            VaultError::RestoreItemMissing => f.write_str("restore not finished: the keychain item for the restore is missing"),
            VaultError::PasswordRequired => f.write_str("this computer has no system key service: a lock password is required"),
            VaultError::RestoreStaged => f.write_str("a restore is staged and finishes on the next start"),
            VaultError::RootChangeInterrupted => f.write_str("root change interrupted; restart required"),
        }
    }
}

impl std::error::Error for VaultError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            VaultError::Slots(e) => Some(e),
            VaultError::Store(e) => Some(e),
            VaultError::Crypto(e) => Some(e),
            VaultError::Recovery(e) => Some(e),
            VaultError::Backup(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
