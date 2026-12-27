use std::sync::Arc;

use rusqlite::types::Value;
use sha2::{Digest, Sha256};

use super::*;
use crate::access::DesktopTier;
use crate::datadir::{INIT_TMP, RESET_TMP, TempDb};
use crate::keystore::{KeyStore, MemoryKeyStore};
use crate::testing::{first_version, first_version_slots};
use crate::vault::open::{OpenOutcome, Vault};

fn sample_meta() -> Meta {
    Meta {
        format_version: 1,
        vault_id: Uuid::from_u128(7),
        root_key_id: [9; 16],
    }
}

fn created() -> (tempfile::TempDir, DataDir) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path()).unwrap();
    Store::create_atomic(&dir, TempDb::Init, &sample_meta()).unwrap();
    fs::rename(dir.path().join(INIT_TMP), dir.path().join(DB_FILE)).unwrap();
    (tmp, dir)
}

#[test]
fn close_for_rename_leaves_single_file() {
    let (_tmp, dir) = created();
    let path = dir.path().join(DB_FILE);
    let store = Store::open(&dir).unwrap().unwrap();
    store.put_secret("host", "h1", "password", b"one").unwrap();
    assert!(dir.path().join(format!("{DB_FILE}-wal")).exists());
    store.close_for_rename().unwrap();
    for suffix in ["-wal", "-shm"] {
        assert!(!dir.path().join(format!("{DB_FILE}{suffix}")).exists(), "{suffix}");
    }
    let conn = Connection::open(&path).unwrap();
    let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0)).unwrap();
    assert_eq!(mode, "delete");
    drop(conn);
    let store = Store::open_at(&path).unwrap();
    assert_eq!(store.get_secret("host", "h1", "password").unwrap(), Some(b"one".to_vec()));
}

#[test]
fn vacuum_leaves_no_deleted_ciphertext_in_the_file() {
    use crate::testing::vault;

    let (tmp, vault) = vault();
    let path = tmp.path().join(DB_FILE);
    vault.put_secret("root-change", "id", "new-root", &[7; 64]).unwrap();
    let blob = vault.store.get_secret("root-change", "id", "new-root").unwrap().unwrap();
    let contains_blob = || fs::read(&path).unwrap().windows(blob.len()).any(|w| w == blob);
    let store = vault.store;
    store.conn.pragma_update(None, "secure_delete", false).unwrap();
    store.delete_secret("root-change", "id", "new-root").unwrap();
    store.close_for_rename().unwrap();
    assert!(contains_blob());
    let store = Store::open_at(&path).unwrap();
    store.vacuum().unwrap();
    store.close_for_rename().unwrap();
    assert!(!contains_blob());
}

#[test]
fn opening_a_missing_database_does_not_interfere_with_atomic_reset() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(DB_FILE);
    assert!(matches!(Store::open_at(&path), Err(StoreError::Sqlite(_))));
    assert!(!path.exists());

    let dir = DataDir::open(tmp.path()).unwrap();
    fs::write(dir.path().join(RESET_TMP), b"garbage").unwrap();
    fs::write(dir.path().join(format!("{RESET_TMP}-wal")), b"garbage").unwrap();
    Store::create_atomic(&dir, TempDb::Reset, &sample_meta()).unwrap();
    let store = Store::open_at(&dir.path().join(RESET_TMP)).unwrap();
    assert_eq!(store.meta().unwrap(), sample_meta());
}

#[test]
fn unremovable_leftover_aborts() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path()).unwrap();
    let leftover = dir.path().join(format!("{RESET_TMP}-shm"));
    fs::create_dir(&leftover).unwrap();
    fs::write(leftover.join("x"), b"x").unwrap();
    let result = Store::create_atomic(&dir, TempDb::Reset, &sample_meta());
    assert!(matches!(result, Err(StoreError::Io(_))));
}

#[test]
fn temporary_database_stays_in_rollback_mode_on_future_format() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path()).unwrap();
    Store::create_atomic(&dir, TempDb::Init, &sample_meta()).unwrap();
    let conn = Connection::open(dir.path().join(INIT_TMP)).unwrap();
    let mode: String = conn.pragma_query_value(None, "journal_mode", |row| row.get(0)).unwrap();
    assert_eq!(mode, "delete");
    drop(conn);
    let path = dir.path().join(INIT_TMP);
    set_format(&path, &[0, 9]);
    assert_eq!(journal_mode(&path), "delete");
    assert!(matches!(Store::open_at(&path), Err(StoreError::UnsupportedFormat(9))));
    assert_eq!(journal_mode(&path), "delete");
    assert!(!dir.path().join(format!("{INIT_TMP}-wal")).exists());
}

#[test]
fn unsupported_schema_is_rejected() {
    let (_tmp, dir) = created();
    let path = dir.path().join(DB_FILE);
    for version in [0, schema::VERSION + 1, 16] {
        Connection::open(&path).unwrap().pragma_update(None, "user_version", version).unwrap();
        assert!(matches!(Store::open_at(&path), Err(StoreError::UnsupportedSchema(v)) if v == version));
        assert_eq!(journal_mode(&path), "delete");
    }
}

type Tables = Vec<(String, Vec<Vec<Value>>)>;

fn contents(path: &Path) -> (i64, Tables) {
    let conn = Connection::open(path).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let rows = |table: &String| {
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table} ORDER BY rowid")).unwrap();
        let columns = stmt.column_count();
        stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let version = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
    (version, tables.iter().map(|table| (table.clone(), rows(table))).collect())
}

#[test]
fn released_versions_never_change() {
    for (sql, digest) in [
        (schema::TABLES, "3d24b2a953b6c5b6160d6e5f8537278213df54eaf9b95b25189623631e63df3c"),
        (schema::STEPS[0], "04b33d0caa3317821c34a234516bff9905cfb43b09f17dfe5ac1ac6f57474d6e"),
        (schema::STEPS[1], "64421149bc804fc01e0033a06b2abc60c1e20d325fc3f7514e9609500141ca31"),
    ] {
        assert_eq!(hex::encode(Sha256::digest(sql)), digest);
    }
}

#[test]
fn a_first_version_database_opens() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(DB_FILE);
    first_version(&path);
    let (_, before) = contents(&path);
    let main = Arc::new(MemoryKeyStore::new());
    main.create(&first_version_slots().encode().unwrap()).unwrap();
    let mut first = None;
    for _ in 0..2 {
        let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(tmp.path()).unwrap(), main.clone()).unwrap() else {
            panic!("expected Ready")
        };
        check_sealed(&vault.store, vault.vault_id(), vault.key().unwrap()).unwrap();
        for token in ["rk_fullkey0-first-version", "rk_readkey0-first-version"] {
            assert_eq!(vault.verify_access_key(token, 0).unwrap().desktop, DesktopTier::None);
        }
        drop(vault);
        let (version, after) = contents(&path);
        assert_eq!(version, schema::VERSION);
        for (table, rows) in &before {
            let kept = &after.iter().find(|(name, _)| name == table).unwrap().1;
            assert!(!rows.is_empty() && rows.len() == kept.len(), "{table}");
            assert!(rows.iter().zip(kept).all(|(old, new)| new.starts_with(old)), "{table}");
        }
        assert_eq!(first.get_or_insert_with(|| after.clone()), &after);
    }
}

#[test]
fn upgraded_and_new_databases_have_the_same_schema() {
    let (tmp, dir) = created();
    let old = tmp.path().join("old.sqlite");
    first_version(&old);
    Store::upgrade(&old).unwrap();
    assert_eq!(Store::schema_of(&old).unwrap(), Store::schema_of(&dir.path().join(DB_FILE)).unwrap());
}

#[test]
fn a_failed_step_leaves_nothing() {
    for (step, conflict) in ["ALTER TABLE access_keys ADD COLUMN desktop TEXT", "CREATE TABLE costs (id TEXT)"]
        .into_iter()
        .enumerate()
    {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(DB_FILE);
        first_version(&path);
        Connection::open(&path).unwrap().execute_batch(conflict).unwrap();
        let before = (contents(&path), Store::schema_of(&path).unwrap());
        assert_eq!(before.0.0, 1);
        assert!(matches!(Store::open_at(&path), Err(StoreError::Sqlite(_))), "step {step}");
        assert_eq!((contents(&path), Store::schema_of(&path).unwrap()), before, "step {step}");
        assert_eq!(journal_mode(&path), "delete");
    }
}

#[test]
fn an_unsupported_format_is_not_upgraded() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(DB_FILE);
    first_version(&path);
    set_format(&path, &[0, 9]);
    let before = fs::read(&path).unwrap();
    assert!(matches!(Store::open_at(&path), Err(StoreError::UnsupportedFormat(9))));
    assert!(matches!(Store::upgrade(&path), Err(StoreError::UnsupportedFormat(9))));
    assert!(fs::read(&path).unwrap() == before);
}

#[test]
fn platform_secrets_reset_with_vault() {
    let (_tmp, dir) = created();
    let mut store = Store::open(&dir).unwrap().unwrap();
    assert_eq!(
        store.conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(),
        schema::VERSION
    );
    let insert = |platform: &str| {
        store
            .conn
            .execute("INSERT INTO platform_secrets VALUES ('s','test',?1,'','[]',0,0,NULL)", [platform])
    };
    assert!(insert("invalid").is_err());
    store.conn.execute("INSERT INTO bench_results VALUES (1, 'local', 0, 1, x'ff')", []).unwrap();
    assert!(store.has_user_data().unwrap());
    insert("other").unwrap();
    store.conn.execute("INSERT INTO host_info VALUES ('local', x'ff', 0)", []).unwrap();
    store.conn.execute("INSERT INTO costs VALUES ('c', x'ff', 0)", []).unwrap();
    assert!(store.has_user_data().unwrap());
    store.wipe_vault(&sample_meta()).unwrap();
    assert_eq!(count(&store, "costs"), 0);
    assert_eq!(count(&store, "host_info"), 0);
    assert_eq!(count(&store, "bench_results"), 0);
    assert_eq!(count(&store, "platform_secrets"), 0);
    assert_eq!(count(&store, "access_key_secrets"), 0);
}

#[test]
fn delete_key_removes_row_and_secret() {
    let (_tmp, dir) = created();
    let store = Store::open(&dir).unwrap().unwrap();
    let key = KeyInfo {
        id: Uuid::from_u128(3),
        name: "k".to_owned(),
        algorithm: "ssh-ed25519".to_owned(),
        public_openssh: "ssh-ed25519 AAAA".to_owned(),
        fingerprint: "SHA256:x".to_owned(),
        created_at: 1,
        updated_at: 1,
    };
    store.insert_key(&key, b"sealed").unwrap();
    store.put_secret(RECORD_KEY, "orphan", FIELD_PRIVATE, b"kept").unwrap();
    let delete = |id| {
        let tx = store.conn.unchecked_transaction().unwrap();
        let deleted = delete_key_in(&tx, id).unwrap();
        tx.commit().unwrap();
        deleted
    };
    assert!(delete(key.id));
    assert!(store.list_keys().unwrap().is_empty());
    assert_eq!(store.get_secret(RECORD_KEY, &key.id.to_string(), FIELD_PRIVATE).unwrap(), None);
    assert!(!delete(key.id));
    assert_eq!(store.get_secret(RECORD_KEY, "orphan", FIELD_PRIVATE).unwrap(), Some(b"kept".to_vec()));
}

#[test]
fn malformed_or_missing_metadata_is_rejected() {
    for (field, first, second) in [
        (
            "vault_id",
            "UPDATE meta SET value = x'00' WHERE key = 'vault_id'",
            "DELETE FROM meta WHERE key = 'root_key_id'",
        ),
        (
            "format_version",
            "DELETE FROM meta WHERE key = 'format_version'",
            "INSERT INTO meta (key, value) VALUES ('format_version', x'000102')",
        ),
    ] {
        let (_tmp, dir) = created();
        let path = dir.path().join(DB_FILE);
        let conn = Connection::open(&path).unwrap();
        conn.execute(first, []).unwrap();
        let store = Store::open_at(&path).unwrap();
        assert!(matches!(store.meta(), Err(StoreError::Malformed)), "{first}");
        conn.execute(second, []).unwrap();
        let store = if field == "format_version" { Store::open_at(&path).unwrap() } else { store };
        assert!(matches!(store.meta(), Err(StoreError::Malformed)), "{second}");
    }
}

fn journal_mode(path: &Path) -> String {
    Connection::open(path)
        .unwrap()
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap()
}

fn set_format(path: &Path, value: &[u8]) {
    Connection::open(path)
        .unwrap()
        .execute("UPDATE meta SET value = ?1 WHERE key = 'format_version'", [value])
        .unwrap();
}

#[test]
fn journal_mode_is_checked() {
    let conn = Connection::open_in_memory().unwrap();
    assert!(matches!(configure(&conn, "WAL"), Err(StoreError::JournalMode(mode)) if mode == "memory"));
}

fn secrets_in(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM secrets", [], |row| row.get(0))
        .unwrap()
}

#[cfg(unix)]
#[test]
fn snapshot_to_a_non_utf8_path() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(OsStr::from_bytes(b"data-\xff"));
    match fs::create_dir(&path) {
        Err(e) if e.raw_os_error() == Some(libc::EILSEQ) => {
            eprintln!("skipped: this filesystem refuses names that are not UTF-8");
            return;
        }
        created => created.unwrap(),
    }
    let dir = DataDir::open(&path).unwrap();
    Store::create_atomic(&dir, TempDb::Init, &sample_meta()).unwrap();
    fs::rename(dir.path().join(INIT_TMP), dir.path().join(DB_FILE)).unwrap();
    let store = Store::open(&dir).unwrap().unwrap();
    store.put_secret("host", "h1", "password", b"one").unwrap();
    let copy = Store::remove_temp(&dir, TempDb::Reset).unwrap();
    store.snapshot_to(&copy).unwrap();
    assert_eq!(
        Store::open_at(&copy).unwrap().get_secret("host", "h1", "password").unwrap(),
        Some(b"one".to_vec())
    );
}

#[test]
fn snapshot_while_another_connection_writes() {
    let (tmp, dir) = created();
    let path = dir.path().join(DB_FILE);
    let store = Store::open(&dir).unwrap().unwrap();
    let writer = {
        let path = path.clone();
        std::thread::spawn(move || {
            let mut conn = Connection::open(path).unwrap();
            conn.busy_timeout(Duration::from_secs(5)).unwrap();
            for i in 0..300 {
                let tx = conn.transaction().unwrap();
                for side in ["a", "b"] {
                    tx.execute("INSERT INTO secrets VALUES ('host', ?1, 'password', x'01', 0)", [format!("{i}{side}")])
                        .unwrap();
                }
                tx.commit().unwrap();
            }
        })
    };
    let mut seen = Vec::new();
    for n in 0..30 {
        let copy = tmp.path().join(format!("copy-{n}.sqlite"));
        store.snapshot_to(&copy).unwrap();
        assert!(Store::looks_safe(&copy).unwrap());
        let rows = secrets_in(&copy);
        assert_eq!(rows % 2, 0, "snapshot {n} saw half a transaction");
        assert_eq!(journal_mode(&copy), "delete");
        assert!(!tmp.path().join(format!("copy-{n}.sqlite-wal")).exists());
        seen.push(rows);
    }
    writer.join().unwrap();
    let last = tmp.path().join("copy-last.sqlite");
    store.snapshot_to(&last).unwrap();
    assert_eq!(secrets_in(&last), 600);
    assert!(seen.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn looks_safe_refuses_triggers_views_and_corruption() {
    for (name, statement) in [
        ("trigger", "CREATE TRIGGER t AFTER INSERT ON keys BEGIN DELETE FROM secrets; END;"),
        ("view", "CREATE VIEW v AS SELECT 1;"),
        ("clean", ""),
    ] {
        let (_tmp, dir) = created();
        let path = dir.path().join(DB_FILE);
        Connection::open(&path).unwrap().execute_batch(statement).unwrap();
        assert_eq!(Store::looks_safe(&path).unwrap(), name == "clean", "{name}");
    }
    let (_tmp, dir) = created();
    let path = dir.path().join(DB_FILE);
    let conn = Connection::open(&path).unwrap();
    for i in 0..300 {
        conn.execute("INSERT INTO secrets VALUES ('host', ?1, 'password', zeroblob(200), 0)", [i])
            .unwrap();
    }
    drop(conn);
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes.len() - 4096;
    bytes[at..at + 16].fill(0);
    fs::write(&path, bytes).unwrap();
    assert!(!Store::looks_safe(&path).unwrap_or(false));
}

#[test]
fn has_user_data_sees_any_table() {
    for table in [
        "INSERT INTO connection_groups (id, parent, name, created_at, updated_at) VALUES ('g', NULL, 'g', 0, 0)",
        "INSERT INTO secrets VALUES ('host', 'h1', 'password', x'01', 0)",
        "INSERT INTO trusted_host_keys VALUES ('h', 22, 'a', 'k', 'f', 0)",
        "INSERT INTO commands (id, line) VALUES ('c', x'01')",
        "INSERT INTO costs VALUES ('c', x'01', 0)",
    ] {
        let (_tmp, dir) = created();
        let store = Store::open(&dir).unwrap().unwrap();
        assert!(!store.has_user_data().unwrap());
        store.conn.execute(table, []).unwrap();
        assert!(store.has_user_data().unwrap(), "{table}");
    }
}

#[test]
fn schema_has_no_rotation_state() {
    let (_tmp, dir) = created();
    let store = Store::open(&dir).unwrap().unwrap();
    for table in ["rotations", "rotation_proofs", "root_changes"] {
        assert!(!store.conn.table_exists(None, table).unwrap());
    }
    for (table, column) in [("keys", "generation"), ("key_deployments", "generation"), ("key_deployments", "rotation")] {
        let count: i64 = store
            .conn
            .query_row("SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2", [table, column], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
}

fn count(store: &Store, table: &str) -> i64 {
    store.conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get(0)).unwrap()
}
