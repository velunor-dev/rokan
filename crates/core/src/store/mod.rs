//! SQLite storage for vault data, SSH profiles, access control and history.
//!
//! Check schema and credential format before upgrading, and upgrade before WAL, so a refused
//! database keeps its content and its version. Missing or malformed format bytes are left for meta
//! validation, which comes after the upgrade.
//! Metadata blobs use a big-endian u16 and 16-byte ids. Never create on open or trust schema
//! functions in external databases. Use the online backup API for a consistent snapshot and
//! native Unix path bytes.
//! Verify journal mode changes and close in DELETE mode before single-file rename:
//! SQLite can ignore a failed checkpoint on close and leave committed pages in WAL.
//! VACUUM rebuilds snapshots to discard free space holding local sessions and deleted paths
//! in backups or obsolete ciphertext after re-encryption.
//! SQLite itself tells of writes that can change what an access key reaches, so no writer can forget to. It does so
//! just before the commit ends: read only with the vault's lock, which the writer still holds then.
//!
//! Keep stored key rows and private blobs transactional.
//! Sealed walks authenticate the original location. Even validation can delete
//! unreadable host info and recent paths, so run it inside the root-change transaction.
//! Roll back on other failures, including audit box or recipient changes.
//!
//! Same-vault restore merges live access keys by hash while preserving staged ids.
//! Rebuild grants by hash against surviving snapshot secrets because key ids can differ.

mod schema;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags, OptionalExtension, ffi, params};
use tokio::sync::watch;
use uuid::Uuid;

use crate::connections::uuid_at;
use crate::datadir::{DB_FILE, DataDir, TempDb};
use crate::keys::KeyInfo;
use crate::vault::envelope::{Aad, EnvelopeError, FORMAT_VERSION, open, seal};
use crate::vault::secrets::{
    FIELD_ENTRY, FIELD_INFO, FIELD_LINE, FIELD_PATH, FIELD_PRIVATE, RECORD_BENCH, RECORD_CLOUD, RECORD_COMMAND, RECORD_COST, RECORD_HOST_INFO, RECORD_KEY,
    RECORD_RECENT_PATH,
};

#[derive(Debug, PartialEq, Eq)]
pub struct Meta {
    pub format_version: u16,
    pub vault_id: Uuid,
    pub root_key_id: [u8; 16],
}

pub struct Store {
    pub(crate) conn: Connection,
    pub(crate) reach: watch::Sender<()>,
}

const REACH: [&str; 3] = ["connections", "connection_groups", "access_key_pauses"];

pub(crate) type SchemaRow = (String, String, String, Option<String>);

const SNAPSHOT_RETRIES: u32 = 50;

pub fn reencrypt(tx: &rusqlite::Transaction<'_>, vault_id: Uuid, from: &[u8; 32], to: &[u8; 32]) -> Result<(), StoreError> {
    walk_sealed(tx, vault_id, from, Some(to))
}

#[cfg(test)]
pub(crate) fn check_sealed(store: &Store, vault_id: Uuid, key: &[u8; 32]) -> Result<(), StoreError> {
    walk_sealed(&store.conn, vault_id, key, None)
}

fn walk_sealed(conn: &Connection, vault_id: Uuid, from: &[u8; 32], to: Option<&[u8; 32]>) -> Result<(), StoreError> {
    let command_aad = format!("'{RECORD_COMMAND}', id, '{FIELD_LINE}'");
    let cost_aad = format!("'{RECORD_COST}', id, '{FIELD_ENTRY}'");
    let bench_aad = format!("'{RECORD_BENCH}', connection || ':' || id || ':' || at || ':' || version, '{FIELD_INFO}'");
    let host_aad = format!("'{RECORD_HOST_INFO}', connection, '{FIELD_INFO}'");
    let recent_aad = format!("'{RECORD_RECENT_PATH}', id, '{FIELD_PATH}'");
    for (table, column, location, droppable) in [
        ("secrets", "blob", "record_type, record_id, field", false),
        ("commands", "line", command_aad.as_str(), false),
        ("costs", "entry", cost_aad.as_str(), false),
        ("bench_results", "sealed", bench_aad.as_str(), false),
        ("host_info", "sealed", host_aad.as_str(), true),
        ("recent_paths", "path", recent_aad.as_str(), true),
    ] {
        let mut read = conn.prepare(&format!(
            "SELECT rowid, {location}, {column} FROM {table} WHERE rowid >= ?1 ORDER BY rowid LIMIT 1"
        ))?;
        let mut update = conn.prepare(&format!("UPDATE {table} SET {column} = ?2 WHERE rowid = ?1"))?;
        let mut delete = conn.prepare(&format!("DELETE FROM {table} WHERE rowid = ?1"))?;
        let mut next = i64::MIN;
        while let Some(row) = read.query([next])?.next()? {
            let id: i64 = row.get(0)?;
            let aad = Aad {
                vault_id,
                record_type: &row.get::<_, String>(1)?,
                record_id: &row.get::<_, String>(2)?,
                field: &row.get::<_, String>(3)?,
            };
            let blob: Vec<u8> = row.get(4)?;
            match open(from, &aad, &blob) {
                Ok(plaintext) => {
                    if let Some(key) = to {
                        update.execute(params![id, seal(key, &aad, &plaintext).map_err(StoreError::Crypto)?])?;
                    }
                }
                Err(_) if droppable => {
                    delete.execute([id])?;
                }
                Err(error) => return Err(StoreError::Crypto(error)),
            }
            let Some(after) = id.checked_add(1) else { break };
            next = after;
        }
    }
    crate::audit::walk_calls(conn, vault_id, from, to)
}

impl Store {
    pub fn create_atomic(dir: &DataDir, tmp: TempDb, meta: &Meta) -> Result<(), StoreError> {
        Store::create_version(&Store::remove_temp(dir, tmp)?, meta, schema::VERSION)
    }

    pub(crate) fn create_version(path: &Path, meta: &Meta, version: i64) -> Result<(), StoreError> {
        let mut conn = Connection::open(path)?;
        configure(&conn, "DELETE")?;
        let tx = conn.transaction()?;
        tx.execute_batch(schema::TABLES)?;
        run_steps(&tx, 1, version)?;
        write_meta(&tx, meta)?;
        tx.commit()?;
        conn.close().map_err(|(_, e)| e)?;
        Ok(())
    }

    pub fn remove_temp(dir: &DataDir, tmp: TempDb) -> Result<PathBuf, StoreError> {
        let path = dir.path().join(tmp.file_name());
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = path.clone().into_os_string();
            file.push(suffix);
            match fs::remove_file(file) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(StoreError::Io(e)),
                _ => {}
            }
        }
        Ok(path)
    }

    pub(crate) fn snapshot_to(&self, path: &Path) -> Result<(), StoreError> {
        let mut dst = Connection::open(path)?;
        {
            let backup = Backup::new(&self.conn, &mut dst)?;
            let mut retries = 0;
            loop {
                match backup.step(-1)? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    _ if retries < SNAPSHOT_RETRIES => {
                        retries += 1;
                        thread::sleep(Duration::from_millis(10));
                    }
                    _ => return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_BUSY), None).into()),
                }
            }
        }
        set_journal_mode(&dst, "DELETE")?;
        dst.close().map_err(|(_, e)| e)?;
        Ok(())
    }

    pub(crate) fn drop_local_data(path: &Path) -> Result<(), StoreError> {
        let conn = Connection::open_with_flags(path, OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE)?;
        conn.execute("DELETE FROM secrets WHERE record_type=?1", [RECORD_CLOUD])?;
        conn.execute_batch("DELETE FROM recent_paths; VACUUM;")?;
        conn.close().map_err(|(_, e)| e)?;
        Ok(())
    }

    pub(crate) fn preserve_access_keys(current: &Path, staged: &Path, vault_id: Uuid) -> Result<(), StoreError> {
        let live = read_only(current)?;
        if !live.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key='vault_id' AND value=?1)",
            [vault_id.as_bytes()],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        let mut keys = live.prepare(
            "SELECT id,name,hash,prefix,tier,desktop,scope,expires_at,created_at,revoked_at,paused_at,last_used_at,max_concurrent,updated_at
             FROM access_keys",
        )?;
        let mut rows = keys.query([])?;
        let mut restored = Connection::open_with_flags(staged, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = restored.transaction()?;
        while let Some(row) = rows.next()? {
            tx.execute(
                "INSERT INTO access_keys (id,name,hash,prefix,tier,desktop,scope,expires_at,created_at,revoked_at,paused_at,last_used_at,max_concurrent,updated_at)
                 VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(hash) DO UPDATE SET
                 name=excluded.name, prefix=excluded.prefix, tier=excluded.tier, desktop=excluded.desktop, scope=excluded.scope,
                 expires_at=excluded.expires_at, created_at=excluded.created_at, revoked_at=coalesce(excluded.revoked_at,access_keys.revoked_at),
                 paused_at=coalesce(excluded.paused_at,access_keys.paused_at),
                 last_used_at=excluded.last_used_at, max_concurrent=excluded.max_concurrent, updated_at=excluded.updated_at",
                rusqlite::params_from_iter((0..14).map(|i| row.get::<_, rusqlite::types::Value>(i)).collect::<rusqlite::Result<Vec<_>>>()?),
            )?;
        }
        {
            let mut pauses = live.prepare("SELECT k.hash,p.connection_id,p.since FROM access_key_pauses p JOIN access_keys k ON k.id=p.key_id")?;
            let mut rows = pauses.query([])?;
            let mut insert = tx.prepare(
                "INSERT INTO access_key_pauses(key_id,connection_id,since)
                 SELECT k.id,c.id,?3 FROM access_keys k JOIN connections c ON c.id=?2 WHERE k.hash=?1
                 ON CONFLICT(key_id,connection_id) DO UPDATE SET since=min(since,excluded.since)",
            )?;
            while let Some(row) = rows.next()? {
                insert.execute(params![row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?])?;
            }
        }
        {
            tx.execute("DELETE FROM access_key_secrets", [])?;
            let mut grants = live.prepare("SELECT k.hash, g.secret_id FROM access_key_secrets g JOIN access_keys k ON k.id=g.key_id")?;
            let mut rows = grants.query([])?;
            let mut insert = tx.prepare(
                "INSERT INTO access_key_secrets (key_id, secret_id)
                 SELECT k.id, s.id FROM access_keys k JOIN platform_secrets s ON s.id=?2 WHERE k.hash=?1",
            )?;
            while let Some(row) = rows.next()? {
                insert.execute(params![row.get::<_, Vec<u8>>(0)?, row.get::<_, String>(1)?])?;
            }
        }
        tx.commit()?;
        restored.close().map_err(|(_, e)| e)?;
        Self::check_sidecars(staged)
    }

    pub(crate) fn pause_restored_keys(path: &Path, device: Option<Uuid>) -> Result<(), StoreError> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.execute("DELETE FROM secrets WHERE record_type=?1", [RECORD_CLOUD])?;
        conn.execute(
            "UPDATE access_keys SET paused_at=unixepoch() WHERE revoked_at IS NULL AND paused_at IS NULL
            AND NOT EXISTS(SELECT 1 FROM meta WHERE key='device_id' AND value=?1)",
            [device.as_ref().map(Uuid::as_bytes)],
        )?;
        conn.close().map_err(|(_, e)| e)?;
        Self::check_sidecars(path)
    }

    pub(crate) fn settle(path: &Path) -> Result<(), StoreError> {
        let conn = Connection::open_with_flags(path, OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE)?;
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        set_journal_mode(&conn, "DELETE")?;
        conn.close().map_err(|(_, e)| e)?;
        Self::check_sidecars(path)
    }

    pub(crate) fn check_sidecars(path: &Path) -> Result<(), StoreError> {
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            match fs::symlink_metadata(file) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(StoreError::Io(e)),
                Ok(_) => return Err(StoreError::Io(io::Error::other("a SQLite sidecar is still beside the database"))),
            }
        }
        Ok(())
    }

    pub(crate) fn upgrade(path: &Path) -> Result<(), StoreError> {
        let store = Store::upgraded(path)?;
        store.conn.close().map_err(|(_, e)| e)?;
        Ok(())
    }

    fn upgraded(path: &Path) -> Result<Store, StoreError> {
        let conn = Connection::open_with_flags(path, OpenFlags::default() - OpenFlags::SQLITE_OPEN_CREATE)?;
        let store = Store {
            conn,
            reach: Default::default(),
        };
        let version = schema_version(&store.conn)?;
        match store.meta_value("format_version").map(u16::from_be_bytes) {
            Ok(FORMAT_VERSION) | Err(StoreError::Malformed) => {}
            Ok(v) => return Err(StoreError::UnsupportedFormat(v)),
            Err(e) => return Err(e),
        }
        if version < schema::VERSION {
            let tx = store.immediate_transaction()?;
            run_steps(&tx, schema_version(&tx)?, schema::VERSION)?;
            tx.commit()?;
            log::info!(target: "store", "schema upgraded from={version} to={}", schema::VERSION);
        }
        Ok(store)
    }

    pub(crate) fn looks_safe(path: &Path) -> Result<bool, StoreError> {
        let conn = read_only(path)?;
        let integrity: String = conn.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
        let active: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type IN ('trigger', 'view'))", [], |row| {
            row.get(0)
        })?;
        Ok(integrity == "ok" && !active)
    }

    pub(crate) fn schema_of(path: &Path) -> Result<(i64, Vec<SchemaRow>), StoreError> {
        let conn = read_only(path)?;
        let version = schema_version(&conn)?;
        let mut stmt = conn.prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        Ok((version, rows.collect::<Result<_, _>>()?))
    }

    pub fn has_user_data(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM connections) OR EXISTS (SELECT 1 FROM connection_groups)
                 OR EXISTS (SELECT 1 FROM forwards) OR EXISTS (SELECT 1 FROM keys)
                 OR EXISTS (SELECT 1 FROM secrets WHERE record_type!=?1) OR EXISTS (SELECT 1 FROM trusted_host_keys)
                 OR EXISTS (SELECT 1 FROM commands) OR EXISTS (SELECT 1 FROM access_keys) OR EXISTS (SELECT 1 FROM tool_calls)
                 OR EXISTS (SELECT 1 FROM platform_secrets) OR EXISTS (SELECT 1 FROM bench_results)
                 OR EXISTS (SELECT 1 FROM costs)",
            [RECORD_CLOUD],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn wipe_vault(&mut self, meta: &Meta) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM secrets; DELETE FROM keys;
             DELETE FROM key_deployments; DELETE FROM commands; DELETE FROM recent_paths; DELETE FROM host_info; DELETE FROM bench_results; DELETE FROM costs;
             DELETE FROM platform_secrets; DELETE FROM access_key_pauses; DELETE FROM access_keys; DELETE FROM tool_calls; DELETE FROM audit_key;",
        )?;
        write_meta(&tx, meta)?;
        tx.commit()?;
        Ok(())
    }

    pub fn vacuum(&self) -> Result<(), StoreError> {
        self.conn.execute_batch("VACUUM")?;
        Ok(())
    }

    pub fn close_for_rename(self) -> Result<(), StoreError> {
        set_journal_mode(&self.conn, "DELETE")?;
        self.conn.close().map_err(|(_, e)| e)?;
        Ok(())
    }

    pub fn open(dir: &DataDir) -> Result<Option<Store>, StoreError> {
        let path = dir.path().join(DB_FILE);
        if let Ok(false) = path.try_exists() {
            return Ok(None);
        }
        Store::open_at(&path).map(Some)
    }

    pub fn open_at(path: &Path) -> Result<Store, StoreError> {
        let mut store = Store::upgraded(path)?;
        log::debug!(target: "store", "schema accepted");
        configure(&store.conn, "WAL")?;
        let written = Arc::new(AtomicBool::new(false));
        let (wrote, reach) = (written.clone(), store.reach.clone());
        store.conn.update_hook(Some(move |_, _: &str, table: &str, _| {
            wrote.fetch_or(REACH.contains(&table), Ordering::Relaxed);
        }))?;
        store.conn.commit_hook(Some(move || {
            if written.swap(false, Ordering::Relaxed) {
                reach.send_replace(());
            }
            false
        }))?;
        Ok(store)
    }

    pub fn meta(&self) -> Result<Meta, StoreError> {
        Ok(Meta {
            format_version: u16::from_be_bytes(self.meta_value("format_version")?),
            vault_id: Uuid::from_bytes(self.meta_value("vault_id")?),
            root_key_id: self.meta_value("root_key_id")?,
        })
    }

    pub(crate) fn put_secret(&self, record_type: &str, record_id: &str, field: &str, blob: &[u8]) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO secrets (record_type, record_id, field, blob, updated_at)
             VALUES (?1, ?2, ?3, ?4, unixepoch())
             ON CONFLICT (record_type, record_id, field)
             DO UPDATE SET blob = excluded.blob, updated_at = excluded.updated_at",
            params![record_type, record_id, field, blob],
        )?;
        Ok(())
    }

    pub(crate) fn get_secret(&self, record_type: &str, record_id: &str, field: &str) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT blob FROM secrets WHERE record_type = ?1 AND record_id = ?2 AND field = ?3",
                params![record_type, record_id, field],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn delete_secret(&self, record_type: &str, record_id: &str, field: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM secrets WHERE record_type = ?1 AND record_id = ?2 AND field = ?3",
            params![record_type, record_id, field],
        )?;
        Ok(())
    }

    pub(crate) fn insert_key(&self, key: &KeyInfo, blob: &[u8]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        insert_key_in(&tx, key, blob)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn list_keys(&self) -> Result<Vec<KeyInfo>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, algorithm, public_openssh, fingerprint, created_at, updated_at
             FROM keys ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(KeyInfo {
                id: uuid_at(row, 0)?,
                name: row.get(1)?,
                algorithm: row.get(2)?,
                public_openssh: row.get(3)?,
                fingerprint: row.get(4)?,
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub(crate) fn immediate_transaction(&self) -> Result<rusqlite::Transaction<'_>, StoreError> {
        Ok(rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)?)
    }

    fn meta_value<const N: usize>(&self, key: &str) -> Result<[u8; N], StoreError> {
        let value: Option<Vec<u8>> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| row.get(0))
            .optional()?;
        value.and_then(|v| v.try_into().ok()).ok_or(StoreError::Malformed)
    }
}

pub(crate) fn insert_key_in(conn: &Connection, key: &KeyInfo, blob: &[u8]) -> Result<(), StoreError> {
    insert_key_row(conn, key)?;
    conn.execute(
        "INSERT INTO secrets (record_type, record_id, field, blob, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![RECORD_KEY, key.id.to_string(), FIELD_PRIVATE, blob, key.updated_at],
    )?;
    Ok(())
}

fn insert_key_row(conn: &Connection, key: &KeyInfo) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO keys (id, name, algorithm, public_openssh, fingerprint, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            key.id.to_string(),
            key.name,
            key.algorithm,
            key.public_openssh,
            key.fingerprint,
            key.created_at,
            key.updated_at,
        ],
    )?;
    Ok(())
}

pub(crate) fn delete_key_in(conn: &Connection, id: Uuid) -> Result<bool, StoreError> {
    let id = id.to_string();
    if conn.execute("DELETE FROM keys WHERE id = ?1", [&id])? == 0 {
        return Ok(false);
    }
    conn.execute(
        "DELETE FROM secrets WHERE record_type = ?1 AND record_id = ?2 AND field = ?3",
        params![RECORD_KEY, id, FIELD_PRIVATE],
    )?;
    Ok(true)
}

fn write_meta(conn: &Connection, meta: &Meta) -> Result<(), StoreError> {
    let rows: [(&str, &[u8]); 3] = [
        ("format_version", &meta.format_version.to_be_bytes()),
        ("vault_id", meta.vault_id.as_bytes()),
        ("root_key_id", &meta.root_key_id),
    ];
    for (key, value) in rows {
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
    }
    Ok(())
}

fn schema_version(conn: &Connection) -> Result<i64, StoreError> {
    let version = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if !(1..=schema::VERSION).contains(&version) {
        return Err(StoreError::UnsupportedSchema(version));
    }
    Ok(version)
}

fn run_steps(tx: &rusqlite::Transaction<'_>, from: i64, to: i64) -> Result<(), StoreError> {
    for step in &schema::STEPS[from as usize - 1..to as usize - 1] {
        tx.execute_batch(step)?;
    }
    tx.pragma_update(None, "user_version", to)?;
    Ok(())
}

fn read_only(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.pragma_update(None, "trusted_schema", "OFF")?;
    Ok(conn)
}

fn configure(conn: &Connection, journal_mode: &str) -> Result<(), StoreError> {
    set_journal_mode(conn, journal_mode)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(())
}

fn set_journal_mode(conn: &Connection, requested: &str) -> Result<(), StoreError> {
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", requested, |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case(requested) {
        return Err(StoreError::JournalMode(mode));
    }
    Ok(())
}

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Crypto(EnvelopeError),
    Io(io::Error),
    Malformed,
    UnsupportedSchema(i64),
    UnsupportedFormat(u16),
    JournalMode(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sqlite(e)
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "database error: {e}"),
            StoreError::Crypto(e) => e.fmt(f),
            StoreError::Io(e) => write!(f, "database file I/O error: {e}"),
            StoreError::Malformed => f.write_str("malformed vault metadata"),
            StoreError::UnsupportedSchema(v) => write!(f, "unsupported database schema version {v}"),
            StoreError::UnsupportedFormat(v) => write!(f, "unsupported credential format version {v}"),
            StoreError::JournalMode(m) => write!(f, "journal mode is {m}, not the one requested"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Sqlite(e) => Some(e),
            StoreError::Crypto(e) => Some(e),
            StoreError::Io(e) => Some(e),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
