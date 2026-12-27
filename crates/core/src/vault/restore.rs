//! Validate and stage a backup without replacing live state until startup.
//!
//! Authenticated SQLite is still untrusted. Check integrity read-only, reject triggers,
//! views and schema differences from a fresh database of the same schema version, and only then
//! upgrade it. Verify both header ids and the public audit recipient against the root.
//! Keep decrypted files private (0600 under 0700) and secrets out of Debug.
//!
//! Recheck live ids under SQLite write reservation both when issuing Checked and
//! when claiming the stage directory. Never overwrite an existing stage.
//! Sync the database, settings and directories and confirm any replacement item
//! before committing by marker rename and directory sync. Cancel must remove and
//! sync away the marker first, even on retry, before deleting the restore item.
//!
//! Finish under the directory lock before reading settings or opening the vault.
//! Every step must survive restart. Match the marker ids to a usable item and
//! upgrade both databases before moving files, since an older version may have staged them.
//! Merge live access changes before archival (see Store::preserve_access_keys). The live database may
//! be a leftover of a root change, which the next opening would delete. Hard-link the settled database
//! and sync before unlinking: even dangling symlinks must survive. A crash can leave two archives.
//! For replacement, compare against the main item at finish, confirm by read-back
//! before deleting the restore item and remove the marker last. The pending record
//! moves into place only after installation. A missing pending record may have
//! already moved or never been staged.
//! shortcut: a staged restore is finished only by the next start, not in process; switching the
//! open vault would need every session, background task and write stopped first.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::ErrorCode;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::backup::{self, BackupError, Header};
use super::envelope::FORMAT_VERSION;
use super::kdf::{Purpose, RootKey, derive_key};
use super::keychain::list_for;
use super::open::{OrphanedVault, Vault, VaultError, read_back};
use super::password::Params;
use super::slots::SlotList;
use crate::datadir::{DB_FILE, ROOT_TMP, SETTINGS_FILE};

use crate::keystore::{KeyStore, KeyStoreError};
use crate::local_fs::{rename_durable, sync_dir, sync_file};
use crate::store::{Meta, Store, StoreError};

pub const CHECK_DIR: &str = "rokan.restore-check";
pub const STAGE_DIR: &str = "rokan.restore";
const STAGED_DB: &str = "db.sqlite";
const STAGED_SETTINGS: &str = "settings.json";
const MARKER: &str = "marker.json";
const MARKER_TMP: &str = "marker.tmp";
pub const RECORD: &str = "restored.json";
const MARKER_VERSION: u32 = 1;

#[derive(Debug, Clone)]
pub struct Current {
    pub ids: Option<(Uuid, [u8; 16])>,
    pub has_data: bool,
    pub orphan: bool,
}

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub hosts: u32,
    pub keys: u32,
    pub secrets: u32,
    pub commands: u32,
    pub costs: u32,
}

fn counts(store: &Store) -> Result<Counts, StoreError> {
    Ok(store.conn.query_row(
        "SELECT (SELECT count(*) FROM connections),(SELECT count(*) FROM keys),(SELECT count(*) FROM secrets WHERE record_type NOT IN ('key',?1)),(SELECT count(*) FROM commands),(SELECT count(*) FROM costs)",
        [super::secrets::RECORD_CLOUD],
        |r| {
            Ok(Counts {
                hosts: r.get(0)?,
                keys: r.get(1)?,
                secrets: r.get(2)?,
                commands: r.get(3)?,
                costs: r.get(4)?,
            })
        },
    )?)
}

impl Checked {
    pub fn counts(&self) -> Counts {
        self.counts
    }
    pub fn current_counts(&self) -> Option<Counts> {
        self.current_counts
    }
}

#[derive(Serialize, Deserialize)]
pub struct RestoreRecord {
    pub device: Option<String>,
    pub created: u64,
    pub at: u64,
    pub undo: Option<String>,
}

pub struct Checked {
    pub record: Option<RestoreRecord>,
    counts: Counts,
    current_counts: Option<Counts>,
    pub header: Header,
    pub prefs: Zeroizing<Vec<u8>>,
    pub same_root: bool,
    pub current_has_data: bool,
    root: RootKey,
    current_ids: Option<(Uuid, [u8; 16])>,
    orphan: bool,
    replace: bool,
    snapshot: TempFile,
}

#[derive(Serialize, Deserialize)]
struct Marker {
    v: u32,
    vault_id: Uuid,
    root_key_id: String,
    keychain: KeychainStep,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum KeychainStep {
    Keep,
    Replace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Step {
    StageFiles,
    StageItem,
    StageMarker,
    ArchiveLinked,
    FinishArchive,
    FinishDb,
    FinishSettings,
    FinishKeychain,
    FinishCleanup,
}

struct TempFile {
    path: PathBuf,
    armed: bool,
}

fn live_store(dir: &Path, orphan: bool) -> Result<Store, VaultError> {
    let db = dir.join(DB_FILE);
    let path = if orphan && !exists(&db)? { dir.join(ROOT_TMP) } else { db };
    Ok(Store::open_at(&path)?)
}

fn check_identity(store: &Store, expected: Option<(Uuid, [u8; 16])>) -> Result<(), VaultError> {
    match store.meta() {
        Ok(meta) if Some((meta.vault_id, meta.root_key_id)) == expected => Ok(()),
        Err(StoreError::Malformed) if expected.is_none() => Ok(()),
        Ok(_) | Err(StoreError::Malformed) => Err(VaultError::Mismatch),
        Err(e) => Err(e.into()),
    }
}

pub fn check(dir: &Path, file: &[u8], root: RootKey, current: Current) -> Result<Checked, VaultError> {
    if backup::read_header(file)?.root_key_id != super::kdf::root_key_id(&root) {
        return Err(BackupError::OtherRoot.into());
    }
    let opened = backup::open(&derive_key(&root, &Purpose::Backup), file)?;
    let header = opened.header;
    let same_root = current.ids.is_some_and(|(_, root_key_id)| root_key_id == header.root_key_id);
    if same_root && current.ids.map(|(vault_id, _)| vault_id) != Some(header.vault_id) {
        return Err(BackupError::OtherVault.into());
    }
    let check_dir = check_dir(dir)?;
    let (snapshot, mut out) = TempFile::create(&check_dir)?;
    out.write_all(&opened.snapshot).map_err(StoreError::Io)?;
    out.sync_all().map_err(StoreError::Io)?;
    drop(out);
    let backup_counts = verify(&check_dir, &snapshot.path, &header, &root)?;
    let store = live_store(dir, current.orphan)?;
    let _tx = store.immediate_transaction()?;
    check_identity(&store, current.ids)?;
    Ok(Checked {
        record: None,
        counts: backup_counts,
        current_counts: current.has_data.then(|| counts(&store)).transpose()?,
        current_ids: current.ids,
        orphan: current.orphan,
        header,
        prefs: opened.prefs,
        same_root,
        current_has_data: current.has_data,
        root,
        replace: current.orphan || !same_root,
        snapshot,
    })
}

pub fn stage(dir: &Path, restore_item: &dyn KeyStore, checked: Checked, settings: &[u8], password: Option<(&[u8], Params)>) -> Result<(), VaultError> {
    let item = checked
        .replace
        .then(|| {
            list_for(restore_item, checked.header.vault_id, &checked.root, password)?
                .encode()
                .map_err(VaultError::from)
        })
        .transpose()?;
    {
        let store = live_store(dir, checked.orphan)?;
        let _tx = store.immediate_transaction()?;
        check_identity(&store, checked.current_ids)?;
        dir_builder().create(dir.join(STAGE_DIR)).map_err(StoreError::Io)?;
    }
    let staged = write_stage(dir, restore_item, checked, item.as_deref().map(Vec::as_slice), settings);
    if staged.is_err() {
        cancel(dir, restore_item)?;
    }
    staged
}

pub fn cancel(dir: &Path, restore_item: &dyn KeyStore) -> Result<(), VaultError> {
    let stage = dir.join(STAGE_DIR);
    remove_if_exists(&stage.join(MARKER))?;
    if exists(&stage)? {
        sync_dir(&stage).map_err(StoreError::Io)?;
    }
    restore_item.delete()?;
    remove_dir_if_exists(&stage)?;
    sync_dir(dir).map_err(StoreError::Io)?;
    Ok(())
}

pub fn settings_file(dir: &Path) -> PathBuf {
    let stage = dir.join(STAGE_DIR);
    let staged = stage.join(STAGED_SETTINGS);
    if stage.join(MARKER).exists() && staged.exists() {
        staged
    } else {
        dir.join(SETTINGS_FILE)
    }
}

pub fn finish(dir: &Path, main: &dyn KeyStore, restore_item: &dyn KeyStore) -> Result<(), VaultError> {
    remove_dir_if_exists(&dir.join(CHECK_DIR))?;
    let stage = dir.join(STAGE_DIR);
    let marker = match fs::read(stage.join(MARKER)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if exists(&stage)? {
                cancel(dir, restore_item)?;
            }
            return Ok(());
        }
        read => read_marker(&read.map_err(StoreError::Io)?)?,
    };
    let list = restore_list(&marker, main, restore_item)?;
    let staged_db = stage.join(STAGED_DB);
    let db = dir.join(DB_FILE);
    let root_tmp = dir.join(ROOT_TMP);
    let pending = exists(&staged_db)?;
    Store::upgrade(if pending { &staged_db } else { &db })?;
    if pending {
        let device = crate::cloud::device_id(dir).ok();
        let current = if exists(&db)? { &db } else { &root_tmp };
        if exists(current)? {
            Store::settle(current)?;
            Store::upgrade(current)?;
            Store::preserve_access_keys(current, &staged_db, marker.vault_id)?;
            archive(dir, current)?;
            reached(Step::FinishArchive)?;
        }
        Store::pause_restored_keys(&staged_db, device)?;
        rename_durable(&staged_db, &db).map_err(StoreError::Io)?;
        sync_dir(&stage).map_err(StoreError::Io)?;
        sync_dir(dir).map_err(StoreError::Io)?;
        reached(Step::FinishDb)?;
    }
    let staged_settings = stage.join(STAGED_SETTINGS);
    if exists(&staged_settings)? {
        rename_durable(&staged_settings, &dir.join(SETTINGS_FILE)).map_err(StoreError::Io)?;
        sync_dir(&stage).map_err(StoreError::Io)?;
        sync_dir(dir).map_err(StoreError::Io)?;
        reached(Step::FinishSettings)?;
    }
    if let Some(bytes) = list {
        match main.load()?.map(Zeroizing::new) {
            Some(current) if *current == *bytes => {}
            Some(current) => main.replace(&current, &bytes)?,
            None => main.create(&bytes)?,
        }
        read_back(main, &bytes)?;
        restore_item.delete()?;
        reached(Step::FinishKeychain)?;
    }
    let pending_record = stage.join(RECORD);
    if exists(&pending_record)? {
        let bytes = fs::read(&pending_record).map_err(StoreError::Io)?;
        let mut record: RestoreRecord = serde_json::from_slice(&bytes).map_err(io::Error::from).map_err(StoreError::Io)?;
        if record.at == 0 {
            record.at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)
                .map_err(StoreError::Io)?
                .as_secs();
            let tmp = stage.join("record.tmp");
            remove_if_exists(&tmp)?;
            write_synced(&tmp, &serde_json::to_vec(&record).map_err(io::Error::from).map_err(StoreError::Io)?)?;
            rename_durable(&tmp, &pending_record).map_err(StoreError::Io)?;
            sync_dir(&stage).map_err(StoreError::Io)?;
        }
        rename_durable(&pending_record, &dir.join(RECORD)).map_err(StoreError::Io)?;
        sync_dir(dir).map_err(StoreError::Io)?;
        sync_dir(&stage).map_err(StoreError::Io)?;
    }
    fs::remove_file(stage.join(MARKER)).map_err(StoreError::Io)?;
    sync_dir(&stage).map_err(StoreError::Io)?;
    remove_dir_if_exists(&stage)?;
    sync_dir(dir).map_err(StoreError::Io)?;
    reached(Step::FinishCleanup).inspect(|_| log::info!(target: "store", "backup restored"))
}

pub(super) fn snapshot(dir: &Path, store: &Store) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let (tmp, out) = TempFile::create(&check_dir(dir)?)?;
    drop(out);
    store.snapshot_to(&tmp.path)?;
    Store::drop_local_data(&tmp.path)?;
    Ok(Zeroizing::new(fs::read(&tmp.path).map_err(StoreError::Io)?))
}

pub(super) fn archive(dir: &Path, db: &Path) -> Result<(), VaultError> {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut n = 0;
    loop {
        let name = match n {
            0 => format!("rokan.orphaned-{secs}.sqlite"),
            n => format!("rokan.orphaned-{secs}-{n}.sqlite"),
        };
        match fs::hard_link(db, dir.join(name)) {
            Ok(()) => break,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(StoreError::Io(e).into()),
        }
    }
    sync_dir(dir).map_err(StoreError::Io)?;
    reached(Step::ArchiveLinked)?;
    fs::remove_file(db).map_err(StoreError::Io)?;
    sync_dir(dir).map_err(StoreError::Io)?;
    Ok(())
}

fn write_stage(dir: &Path, restore_item: &dyn KeyStore, mut checked: Checked, item: Option<&[u8]>, settings: &[u8]) -> Result<(), VaultError> {
    let stage = dir.join(STAGE_DIR);
    let staged_db = stage.join(STAGED_DB);
    checked.snapshot.rename_to(&staged_db)?;
    sync_file(&staged_db).map_err(StoreError::Io)?;
    write_synced(&stage.join(STAGED_SETTINGS), settings)?;
    if let Some(record) = checked.record {
        write_synced(
            &stage.join(RECORD),
            &serde_json::to_vec(&record).map_err(io::Error::from).map_err(StoreError::Io)?,
        )?;
    }
    sync_dir(&stage).map_err(StoreError::Io)?;
    sync_dir(dir).map_err(StoreError::Io)?;
    reached(Step::StageFiles)?;
    if let Some(bytes) = item {
        match restore_item.create(bytes) {
            Err(KeyStoreError::Exists) => {
                restore_item.delete()?;
                restore_item.create(bytes)?;
            }
            created => created?,
        }
        read_back(restore_item, bytes)?;
        reached(Step::StageItem)?;
    }
    let marker = Marker {
        v: MARKER_VERSION,
        vault_id: checked.header.vault_id,
        root_key_id: hex::encode(checked.header.root_key_id),
        keychain: if item.is_some() { KeychainStep::Replace } else { KeychainStep::Keep },
    };
    write_synced(
        &stage.join(MARKER_TMP),
        &serde_json::to_vec(&marker).map_err(io::Error::from).map_err(StoreError::Io)?,
    )?;
    rename_durable(&stage.join(MARKER_TMP), &stage.join(MARKER)).map_err(StoreError::Io)?;
    sync_dir(&stage).map_err(StoreError::Io)?;
    reached(Step::StageMarker)
}

fn verify(check_dir: &Path, path: &Path, header: &Header, root: &RootKey) -> Result<Counts, VaultError> {
    if !Store::looks_safe(path).map_err(unsafe_db)? {
        return Err(BackupError::Unsafe.into());
    }
    let schema = Store::schema_of(path).map_err(unsafe_db)?;
    let expected = Meta {
        format_version: FORMAT_VERSION,
        vault_id: header.vault_id,
        root_key_id: header.root_key_id,
    };
    let (reference, out) = TempFile::create(check_dir)?;
    drop(out);
    Store::create_version(&reference.path, &expected, schema.0)?;
    if schema != Store::schema_of(&reference.path)? {
        return Err(BackupError::Unsafe.into());
    }
    let store = Store::open_at(path).map_err(unsafe_db)?;
    let meta = store.meta().map_err(unsafe_db)?;
    crate::audit::check_public(&store.conn, header.vault_id, &derive_key(root, &Purpose::Vault)).map_err(unsafe_db)?;
    store.list_keys().map_err(unsafe_db)?;
    let result = counts(&store).map_err(unsafe_db)?;
    store.close_for_rename()?;
    if meta != expected {
        return Err(BackupError::Unsafe.into());
    }
    Ok(result)
}

fn unsafe_db(e: StoreError) -> VaultError {
    match e {
        StoreError::Sqlite(e) if matches!(e.sqlite_error_code(), Some(ErrorCode::DiskFull | ErrorCode::SystemIoFailure)) => StoreError::Sqlite(e).into(),
        StoreError::Sqlite(_) | StoreError::Malformed => BackupError::Unsafe.into(),
        StoreError::UnsupportedSchema(v) if v < 1 => BackupError::Unsafe.into(),
        e => e.into(),
    }
}

fn read_marker(bytes: &[u8]) -> Result<Marker, VaultError> {
    match serde_json::from_slice::<Marker>(bytes) {
        Ok(marker) if marker.v == MARKER_VERSION => Ok(marker),
        _ => Err(StoreError::Io(io::Error::new(io::ErrorKind::InvalidData, "unreadable restore marker")).into()),
    }
}

fn restore_list(marker: &Marker, main: &dyn KeyStore, restore_item: &dyn KeyStore) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
    let ours = |bytes: &[u8]| SlotList::decode(bytes).is_ok_and(|list| list.vault_id == marker.vault_id && hex::encode(list.root_key_id) == marker.root_key_id);
    if marker.keychain == KeychainStep::Replace
        && let Some(bytes) = restore_item.load()?.map(Zeroizing::new)
        && ours(&bytes)
    {
        return Ok(Some(bytes));
    }
    if main.load()?.map(Zeroizing::new).is_some_and(|bytes| ours(&bytes)) {
        return Ok(None);
    }
    Err(VaultError::RestoreItemMissing)
}

fn check_dir(dir: &Path) -> Result<PathBuf, VaultError> {
    let path = dir.join(CHECK_DIR);
    match dir_builder().create(&path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(StoreError::Io(e).into()),
        _ => Ok(path),
    }
}

fn dir_builder() -> fs::DirBuilder {
    #[cfg(unix)]
    {
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    }
    #[cfg(not(unix))]
    fs::DirBuilder::new()
}

fn new_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path)
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    let mut file = new_file(path).map_err(StoreError::Io)?;
    file.write_all(bytes).map_err(StoreError::Io)?;
    file.sync_all().map_err(StoreError::Io)?;
    Ok(())
}

fn exists(path: &Path) -> Result<bool, VaultError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(StoreError::Io(e).into()),
    }
}

fn remove_if_exists(path: &Path) -> Result<(), VaultError> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(StoreError::Io(e).into()),
        _ => Ok(()),
    }
}

fn remove_dir_if_exists(path: &Path) -> Result<(), VaultError> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(StoreError::Io(e).into()),
        _ => Ok(()),
    }
}

impl Vault {
    pub(crate) fn restore_staged(&self) -> Result<bool, VaultError> {
        self.active_store()?;
        exists(&self.dir.path().join(STAGE_DIR))
    }

    pub fn current(&self) -> Result<Current, VaultError> {
        let store = self.active_store()?;
        Ok(Current {
            ids: Some((self.vault_id(), self.root_key_id())),
            has_data: store.has_user_data()?,
            orphan: false,
        })
    }
}

impl OrphanedVault {
    pub fn current(&self) -> Result<Current, VaultError> {
        Ok(Current {
            ids: self.meta.as_ref().map(|m| (m.vault_id, m.root_key_id)),
            has_data: self.store.has_user_data()?,
            orphan: true,
        })
    }
}

impl TempFile {
    fn create(dir: &Path) -> Result<(TempFile, File), VaultError> {
        let mut name = [0; 16];
        getrandom::fill(&mut name).map_err(|_| VaultError::Rng)?;
        let path = dir.join(format!("{}.sqlite", hex::encode(name)));
        let file = new_file(&path).map_err(StoreError::Io)?;
        Ok((TempFile { path, armed: true }, file))
    }

    fn rename_to(&mut self, to: &Path) -> Result<(), VaultError> {
        rename_durable(&self.path, to).map_err(StoreError::Io)?;
        self.armed = false;
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            for suffix in ["", "-journal", "-wal", "-shm"] {
                let mut file = self.path.as_os_str().to_owned();
                file.push(suffix);
                let _ = fs::remove_file(file);
            }
        }
    }
}

impl fmt::Debug for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Checked")
            .field("header", &self.header)
            .field("same_root", &self.same_root)
            .field("current_has_data", &self.current_has_data)
            .finish_non_exhaustive()
    }
}

#[cfg(not(test))]
fn reached(_: Step) -> Result<(), VaultError> {
    Ok(())
}

#[cfg(test)]
fn reached(step: Step) -> Result<(), VaultError> {
    tests::fault(step)
}

#[cfg(test)]
pub(super) mod tests;
