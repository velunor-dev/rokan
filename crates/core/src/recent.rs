//! Encrypted recent remote paths per connection. Use the exact stored row id as
//! AAD and seq for recency. Connection, kind and time remain visible. Check that
//! the connection still exists in the write transaction to avoid orphaned entries.
//!
//! Skip damaged rows so one bad path cannot block the list. They can age out,
//! and root changes drop paths that fail authentication. Exclude paths from backups.

use rusqlite::{Connection, params};
use uuid::Uuid;

use crate::store::StoreError;
use crate::vault::open::{Vault, VaultError, random_uuid};
use crate::vault::secrets::{FIELD_PATH, RECORD_RECENT_PATH};

pub const RECENT_LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentPath {
    pub id: Uuid,
    pub connection: Uuid,
    pub folder: bool,
    pub path: String,
    pub used_at: i64,
}

type Row = (String, String, bool, i64, Vec<u8>);

impl Vault {
    pub fn list_recent_paths(&self) -> Result<Vec<RecentPath>, VaultError> {
        self.key()?;
        self.open_recent(&self.active_store()?.conn, None)
    }

    pub fn record_recent_paths(&self, connection: Uuid, used: &[(bool, String)]) -> Result<Vec<RecentPath>, VaultError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        if !exists(&tx, connection)? {
            drop(tx);
            return self.list_recent_paths();
        }
        let mut known: Vec<(Uuid, String)> = self
            .open_recent(&tx, Some(connection))?
            .into_iter()
            .map(|recent| (recent.id, recent.path))
            .collect();
        for (folder, path) in used {
            match known.iter().find(|(_, known)| known == path) {
                Some((id, _)) => touch(&tx, *id, *folder)?,
                None => {
                    let id = random_uuid()?;
                    let blob = self.seal_secret(RECORD_RECENT_PATH, &id.to_string(), FIELD_PATH, path.as_bytes())?;
                    insert(&tx, id, connection, *folder, &blob)?;
                    known.push((id, path.clone()));
                }
            }
        }
        trim(&tx, connection)?;
        tx.commit()?;
        self.list_recent_paths()
    }

    pub fn delete_recent_path(&self, id: Uuid) -> Result<(), VaultError> {
        self.active_store()?.conn.execute("DELETE FROM recent_paths WHERE id = ?1", [id.to_string()])?;
        Ok(())
    }

    fn open_recent(&self, conn: &Connection, connection: Option<Uuid>) -> Result<Vec<RecentPath>, VaultError> {
        let mut opened = Vec::new();
        for (text, owner, folder, used_at, blob) in sealed_rows(conn, connection)? {
            let plaintext = match self.open_secret(RECORD_RECENT_PATH, &text, FIELD_PATH, &blob) {
                Err(VaultError::Crypto(_)) => continue,
                result => result?,
            };
            if let (Some(id), Some(connection), Ok(path)) = (canonical(&text), canonical(&owner), std::str::from_utf8(&plaintext)) {
                opened.push(RecentPath {
                    id,
                    connection,
                    folder,
                    path: path.to_owned(),
                    used_at,
                });
            }
        }
        Ok(opened)
    }
}

fn canonical(text: &str) -> Option<Uuid> {
    Uuid::try_parse(text).ok().filter(|id| id.to_string() == text)
}

fn sealed_rows(conn: &Connection, connection: Option<Uuid>) -> Result<Vec<Row>, StoreError> {
    let mut stmt = conn.prepare("SELECT id, connection, folder, used_at, path FROM recent_paths WHERE ?1 IS NULL OR connection = ?1 ORDER BY seq DESC")?;
    let rows = stmt.query_map([connection.map(|id| id.to_string())], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn exists(conn: &Connection, connection: Uuid) -> Result<bool, StoreError> {
    Ok(
        conn.query_row("SELECT EXISTS (SELECT 1 FROM connections WHERE id = ?1)", [connection.to_string()], |row| {
            row.get(0)
        })?,
    )
}

fn touch(conn: &Connection, id: Uuid, folder: bool) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE recent_paths SET seq = (SELECT max(seq) + 1 FROM recent_paths), folder = ?2, used_at = unixepoch() WHERE id = ?1",
        params![id.to_string(), folder],
    )?;
    Ok(())
}

fn insert(conn: &Connection, id: Uuid, connection: Uuid, folder: bool, blob: &[u8]) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO recent_paths (id, connection, folder, used_at, path) VALUES (?1, ?2, ?3, unixepoch(), ?4)",
        params![id.to_string(), connection.to_string(), folder, blob],
    )?;
    Ok(())
}

fn trim(conn: &Connection, connection: Uuid) -> Result<(), StoreError> {
    conn.execute(
        "DELETE FROM recent_paths WHERE connection = ?1
             AND seq NOT IN (SELECT seq FROM recent_paths WHERE connection = ?1 ORDER BY seq DESC LIMIT ?2)",
        params![connection.to_string(), RECENT_LIMIT],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use super::*;
    use crate::datadir::DataDir;
    use crate::keystore::{KeyStore, MemoryKeyStore};
    use crate::testing::draft;
    use crate::vault::open::OpenOutcome;

    fn vault() -> (tempfile::TempDir, Vault, Uuid, Uuid) {
        let (dir, vault) = crate::testing::vault();
        let mut ids = ["a", "b"].map(|name| vault.create_connection(draft(name, "host.example")).unwrap().id);
        ids.sort();
        (dir, vault, ids[0], ids[1])
    }

    fn paths(list: &[RecentPath]) -> Vec<(Uuid, bool, &str)> {
        list.iter().map(|recent| (recent.connection, recent.folder, recent.path.as_str())).collect()
    }

    fn record(vault: &Vault, connection: Uuid, folder: bool, path: &str) -> Vec<RecentPath> {
        vault.record_recent_paths(connection, &[(folder, path.to_owned())]).unwrap()
    }

    #[test]
    fn recent_paths_preserve_order_and_are_encrypted_at_rest() {
        let (dir, vault, a, b) = vault();
        record(&vault, a, true, "/srv");
        let odd = "/tmp/line\nbreak é";
        vault.record_recent_paths(b, &[(false, "/etc/hosts".into()), (false, odd.into())]).unwrap();
        let listed = vault.list_recent_paths().unwrap();
        assert_eq!(paths(&listed), [(b, false, odd), (b, false, "/etc/hosts"), (a, true, "/srv")]);
        assert!(listed.iter().all(|recent| recent.used_at > 0));
        let marker = "/marker-5d2a-secret-path";
        record(&vault, a, false, marker);
        drop(vault);
        for entry in fs::read_dir(dir.path()).unwrap() {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()), "{path:?}");
        }
    }

    #[test]
    fn a_path_used_again_keeps_its_row_and_moves_first() {
        let (_dir, vault, a, b) = vault();
        let first = record(&vault, a, true, "/srv")[0].clone();
        record(&vault, a, false, "/etc/hosts");
        record(&vault, b, true, "/srv");
        vault
            .store
            .conn
            .execute("UPDATE recent_paths SET used_at = 1 WHERE id = ?1", [first.id.to_string()])
            .unwrap();
        let listed = record(&vault, a, false, "/srv");
        assert_eq!(paths(&listed), [(a, false, "/srv"), (b, true, "/srv"), (a, false, "/etc/hosts")]);
        assert_eq!(listed[0].id, first.id);
        assert!(listed[0].used_at > 1);
        let twice = vault.record_recent_paths(a, &[(true, "/x".into()), (true, "/x".into())]).unwrap();
        assert_eq!(twice.iter().filter(|recent| recent.path == "/x").count(), 1);
    }

    #[test]
    fn each_connection_keeps_its_newest_200() {
        let (_dir, vault, a, b) = vault();
        record(&vault, b, true, "/b");
        let used: Vec<(bool, String)> = (0..RECENT_LIMIT + 5).map(|n| (false, format!("/f{n}"))).collect();
        vault.record_recent_paths(a, &used).unwrap();
        let listed = vault.list_recent_paths().unwrap();
        let of_a: Vec<&str> = listed
            .iter()
            .filter(|recent| recent.connection == a)
            .map(|recent| recent.path.as_str())
            .collect();
        assert_eq!(of_a.len(), RECENT_LIMIT);
        assert_eq!(of_a[0], format!("/f{}", RECENT_LIMIT + 4));
        assert!(!of_a.contains(&"/f4"));
        assert!(listed.iter().any(|recent| recent.connection == b));
    }

    #[test]
    fn deleting_recent_paths_and_connections_rejects_late_writes() {
        let (_dir, vault, a, other) = vault();
        record(&vault, a, true, "/a");
        let removed = record(&vault, a, true, "/b")[0].id;
        vault.delete_recent_path(removed).unwrap();
        vault.delete_recent_path(removed).unwrap();
        assert_eq!(paths(&vault.list_recent_paths().unwrap()), [(a, true, "/a")]);
        record(&vault, other, true, "/b");
        vault.delete_connection(a).unwrap();
        assert_eq!(paths(&record(&vault, a, true, "/a")), [(other, true, "/b")]);
        let rows: i64 = vault.store.conn.query_row("SELECT count(*) FROM recent_paths", [], |row| row.get(0)).unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn unreadable_rows_are_skipped_and_lock_denies_reads_and_writes() {
        let (_dir, mut vault, a, _) = vault();
        record(&vault, a, true, "/a");
        record(&vault, a, true, "/b");
        let conn = &vault.store.conn;
        conn.execute("UPDATE recent_paths SET path = (SELECT path FROM recent_paths WHERE seq = 2) WHERE seq = 1", [])
            .unwrap();
        let id = Uuid::from_u128(9).to_string();
        let blob = vault.seal_secret(RECORD_RECENT_PATH, &id, FIELD_PATH, &[0xff, 0xfe]).unwrap();
        conn.execute(
            "INSERT INTO recent_paths (id, connection, folder, used_at, path) VALUES (?1, ?2, 0, 0, ?3)",
            params![id, a.to_string(), blob],
        )
        .unwrap();
        assert_eq!(paths(&vault.list_recent_paths().unwrap()), [(a, true, "/b")]);
        assert_eq!(paths(&record(&vault, a, false, "/a")), [(a, false, "/a"), (a, true, "/b")]);
        record(&vault, a, true, "/a");
        vault.clear_key();
        assert!(matches!(vault.list_recent_paths(), Err(VaultError::Locked)));
        assert!(matches!(vault.record_recent_paths(a, &[(true, "/a".into())]), Err(VaultError::Locked)));
    }

    #[test]
    fn a_reset_vault_has_no_recent_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let keys = Arc::new(MemoryKeyStore::new());
        let open = || Vault::open(DataDir::open(tmp.path()).unwrap(), keys.clone()).unwrap();
        let OpenOutcome::Ready(vault) = open() else { panic!("expected Ready") };
        let a = vault.create_connection(draft("a", "host.example")).unwrap().id;
        record(&vault, a, true, "/srv");
        drop(vault);
        keys.delete().unwrap();
        let OpenOutcome::RootMissing(orphan) = open() else {
            panic!("expected RootMissing")
        };
        drop(orphan.reset(None).unwrap());
        let OpenOutcome::Ready(vault) = open() else { panic!("expected Ready") };
        assert!(vault.list_recent_paths().unwrap().is_empty());
    }
}
