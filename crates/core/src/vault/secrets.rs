//! Seal vault fields and persist encrypted host information and benchmarks.
//!
//! Keep generic access crate-private. Check the key before looking up a secret so
//! a locked read cannot reveal presence. Deletion needs no decryption. Authenticate
//! the exact record type, id and field, including variable names for platform secrets.
//! Benchmark ids in AAD use connection:id:time:version and must match store/mod.rs.
//! Guard remote results against endpoint changes in the write itself.

use rokan_collect::{Info, decode_info, encode_info};
use rusqlite::OptionalExtension;
use std::collections::HashMap;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::envelope::{Aad, open, seal};
use super::open::{Vault, VaultError};

pub(crate) const RECORD_CLOUD: &str = "cloud";
pub const RECORD_KEY: &str = "key";
pub const FIELD_PRIVATE: &str = "private";
pub const RECORD_CONNECTION: &str = "connection";
pub const FIELD_PASSWORD: &str = "password";
pub const FIELD_PROXY_PASSWORD: &str = "proxy-password";
pub const RECORD_COMMAND: &str = "command";
pub const FIELD_LINE: &str = "line";
pub(crate) const RECORD_COST: &str = "cost";
pub(crate) const FIELD_ENTRY: &str = "entry";
pub const RECORD_RECENT_PATH: &str = "recent-path";
pub const FIELD_PATH: &str = "path";
pub(crate) const RECORD_HOST_INFO: &str = "host-info";
pub(crate) const FIELD_INFO: &str = "info";
pub const RECORD_PLATFORM_SECRET: &str = "platform-secret";

pub(crate) const RECORD_BENCH: &str = "bench-result";

#[derive(Debug, Clone, PartialEq)]
pub struct BenchResult {
    pub id: i64,
    pub connection: Uuid,
    pub at: i64,
    pub outcome: rokan_bench::Outcome,
    pub info: Info,
}

impl Vault {
    pub fn cloud_session(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        self.get_secret(RECORD_CLOUD, "desktop", "session")
    }

    pub fn save_cloud_session(&self, session: Option<&[u8]>) -> Result<(), VaultError> {
        match session {
            Some(bytes) => self.put_secret(RECORD_CLOUD, "desktop", "session", bytes),
            None => self.delete_secret(RECORD_CLOUD, "desktop", "session"),
        }
    }

    pub fn save_bench_result(&self, result: &BenchResult, endpoint: Option<&rokan_ssh::Endpoint>) -> Result<Option<i64>, VaultError> {
        self.key()?;
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let connection = result.connection.to_string();
        let version = result.outcome.version;
        let at = result.at;
        let id: Option<i64> = tx
            .query_row(
                "INSERT INTO bench_results (connection, at, version, sealed)
             SELECT ?1, ?2, ?3, x'' WHERE ?4 OR EXISTS (SELECT 1 FROM connections WHERE id = ?1 AND host = ?5 AND port = ?6)
             RETURNING id",
                rusqlite::params![
                    connection,
                    at,
                    version,
                    result.connection.is_nil(),
                    endpoint.map(|e| &e.host),
                    endpoint.map(|e| e.port)
                ],
                |row| row.get(0),
            )
            .optional()?;
        let Some(id) = id else { return Ok(None) };
        let location = format!("{connection}:{id}:{at}:{version}");
        let text = format!("{}\n{}", rokan_bench::encode_outcome(&result.outcome), encode_info(&result.info));
        let blob = self.seal_secret(RECORD_BENCH, &location, FIELD_INFO, text.as_bytes())?;
        tx.execute("UPDATE bench_results SET sealed = ?1 WHERE id = ?2", rusqlite::params![blob, id])?;
        tx.commit()?;
        Ok(Some(id))
    }

    pub fn list_bench_results(&self) -> Result<Vec<BenchResult>, VaultError> {
        self.key()?;
        let mut query = self
            .active_store()?
            .conn
            .prepare("SELECT id, connection, at, version, sealed FROM bench_results ORDER BY at DESC, id DESC")?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Vec<u8>>(4)?,
            ))
        })?;
        let mut results = Vec::new();
        for row in rows {
            let (id, connection, at, version, blob) = row?;
            let location = format!("{connection}:{id}:{at}:{version}");
            let text = self.open_secret(RECORD_BENCH, &location, FIELD_INFO, &blob)?;
            if let Ok(connection) = Uuid::parse_str(&connection)
                && let Some((scores, config)) = std::str::from_utf8(&text).ok().and_then(|s| s.split_once("\n\n"))
                && let Some(outcome) = rokan_bench::decode_outcome(scores)
                && let Some(info) = decode_info(config)
            {
                results.push(BenchResult {
                    id,
                    connection,
                    at,
                    outcome,
                    info,
                });
            }
        }
        Ok(results)
    }

    pub fn list_host_info(&self) -> Result<HashMap<Uuid, (Info, i64)>, VaultError> {
        self.key()?;
        let mut query = self.active_store()?.conn.prepare("SELECT connection, sealed, at FROM host_info")?;
        let rows = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?, row.get::<_, i64>(2)?)))?;
        let mut hosts = HashMap::new();
        for row in rows {
            let (id, blob, at) = row?;
            let plaintext = match self.open_secret(RECORD_HOST_INFO, &id, FIELD_INFO, &blob) {
                Err(VaultError::Crypto(_)) => continue,
                result => result?,
            };
            if let (Ok(id), Some(info)) = (Uuid::parse_str(&id), std::str::from_utf8(&plaintext).ok().and_then(decode_info)) {
                hosts.insert(id, (info, at));
            }
        }
        Ok(hosts)
    }

    pub fn host_os(&self, connection: Uuid) -> Result<Option<String>, VaultError> {
        self.key()?;
        let id = connection.to_string();
        let blob = self
            .active_store()?
            .conn
            .query_row("SELECT sealed FROM host_info WHERE connection = ?1", [&id], |row| row.get::<_, Vec<u8>>(0))
            .optional()?;
        let Some(blob) = blob else { return Ok(None) };
        let plaintext = match self.open_secret(RECORD_HOST_INFO, &id, FIELD_INFO, &blob) {
            Err(VaultError::Crypto(_)) => return Ok(None),
            result => result?,
        };
        Ok(std::str::from_utf8(&plaintext).ok().and_then(decode_info).map(|info| info.os))
    }

    pub fn forget_host_info(&self, connection: Uuid) -> Result<(), VaultError> {
        self.key()?;
        self.active_store()?
            .conn
            .execute("DELETE FROM host_info WHERE connection = ?1", [connection.to_string()])?;
        Ok(())
    }

    pub fn save_host_info(&self, connection: Uuid, endpoint: Option<&rokan_ssh::Endpoint>, info: &Info) -> Result<Option<i64>, VaultError> {
        let id = connection.to_string();
        let blob = self.seal_secret(RECORD_HOST_INFO, &id, FIELD_INFO, encode_info(info).as_bytes())?;
        let at = self
            .active_store()?
            .conn
            .query_row(
                "INSERT INTO host_info (connection, sealed, at)
                 SELECT ?1, ?2, unixepoch() WHERE ?3 OR EXISTS (SELECT 1 FROM connections WHERE id = ?1 AND host = ?4 AND port = ?5)
                 ON CONFLICT(connection) DO UPDATE SET sealed = excluded.sealed, at = excluded.at RETURNING at",
                rusqlite::params![id, blob, connection.is_nil(), endpoint.map(|e| &e.host), endpoint.map(|e| e.port)],
                |row| row.get(0),
            )
            .optional()?;
        Ok(at)
    }

    pub(crate) fn put_secret(&self, record_type: &str, record_id: &str, field: &str, plaintext: &[u8]) -> Result<(), VaultError> {
        let blob = self.seal_secret(record_type, record_id, field, plaintext)?;
        Ok(self.active_store()?.put_secret(record_type, record_id, field, &blob)?)
    }

    pub(crate) fn get_secret(&self, record_type: &str, record_id: &str, field: &str) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        let key = self.key()?;
        let Some(blob) = self.active_store()?.get_secret(record_type, record_id, field)? else {
            return Ok(None);
        };
        Ok(Some(open(key, &self.aad(record_type, record_id, field), &blob)?))
    }

    pub(crate) fn delete_secret(&self, record_type: &str, record_id: &str, field: &str) -> Result<(), VaultError> {
        Ok(self.active_store()?.delete_secret(record_type, record_id, field)?)
    }

    pub(crate) fn seal_secret(&self, record_type: &str, record_id: &str, field: &str, plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
        Ok(seal(self.key()?, &self.aad(record_type, record_id, field), plaintext)?)
    }

    pub(crate) fn open_secret(&self, record_type: &str, record_id: &str, field: &str, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        Ok(open(self.key()?, &self.aad(record_type, record_id, field), blob)?)
    }

    fn aad<'a>(&self, record_type: &'a str, record_id: &'a str, field: &'a str) -> Aad<'a> {
        Aad {
            vault_id: self.vault_id,
            record_type,
            record_id,
            field,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rusqlite::Connection;

    use crate::datadir::DB_FILE;
    use crate::testing::vault;
    use crate::vault::envelope::EnvelopeError;
    use crate::vault::open::{Vault, VaultError};

    #[test]
    fn reencrypt_rewraps_every_secret_and_command() {
        use crate::store::reencrypt;
        use crate::testing::{cost, draft};
        use zeroize::Zeroizing;

        let (_tmp, mut vault) = vault();
        let key = vault.generate_ed25519("stored").unwrap();
        let private = vault.private_key(key.id).unwrap();
        let connection = vault.create_connection(draft("test", "host.example")).unwrap().id;
        vault.set_connection_password(connection, Some("login")).unwrap();
        vault.set_proxy_password(connection, Some("proxy")).unwrap();
        vault.record_command("first").unwrap();
        let history = vault.record_command("second").unwrap();
        let costs = vault
            .save_costs(&[(None, cost("web", &[connection])), (None, cost("example.com", &[]))])
            .unwrap();
        let info = rokan_collect::info("");
        let endpoint = rokan_ssh::Endpoint {
            host: "host.example".into(),
            port: 22,
        };
        vault.save_host_info(connection, Some(&endpoint), &info).unwrap().unwrap();
        let mut bench = super::BenchResult {
            id: 0,
            connection,
            at: 13,
            info: info.clone(),
            outcome: rokan_bench::decode_outcome("version 1\ncpu null null 0\nmemory 15\ndisk -\n").unwrap(),
        };
        bench.id = vault.save_bench_result(&bench, Some(&endpoint)).unwrap().unwrap();
        let next = Zeroizing::new([42; 32]);
        let tx = vault.store.conn.unchecked_transaction().unwrap();
        reencrypt(&tx, vault.vault_id(), vault.key().unwrap(), &next).unwrap();
        tx.commit().unwrap();

        assert!(vault.private_key(key.id).is_err());
        assert!(vault.connection_password(connection).is_err());
        assert!(vault.proxy_password(connection).is_err());
        assert!(vault.list_commands().is_err());
        assert!(vault.costs().is_err());
        vault.vault_key = Some(next);
        assert!(vault.private_key(key.id).unwrap() == private);
        assert!(vault.connection_password(connection).unwrap().unwrap().as_str() == "login");
        assert!(vault.proxy_password(connection).unwrap().unwrap().as_str() == "proxy");
        assert_eq!(vault.list_commands().unwrap(), history);
        assert_eq!(vault.costs().unwrap(), costs);
        assert_eq!(vault.list_host_info().unwrap()[&connection].0, info);
        assert_eq!(vault.list_bench_results().unwrap(), [bench]);
    }

    #[test]
    fn damaged_bench_history_blocks_reencryption_without_deleting_rows() {
        use crate::store::{check_sealed, reencrypt};
        let (_tmp, vault) = vault();
        let conn = &vault.store.conn;
        conn.execute("INSERT INTO bench_results VALUES (1, ?1, 13, 1, x'ff')", [uuid::Uuid::nil().to_string()])
            .unwrap();
        let read_failed = vault.list_bench_results().is_err();
        let checked = check_sealed(&vault.store, vault.vault_id(), vault.key().unwrap());
        let tx = conn.unchecked_transaction().unwrap();
        let reencrypted = reencrypt(&tx, vault.vault_id(), vault.key().unwrap(), &[42; 32]);
        drop(tx);
        assert!(read_failed && checked.is_err() && reencrypted.is_err());
        assert_eq!(
            conn.query_row("SELECT hex(sealed) FROM bench_results WHERE id=1", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "FF"
        );
    }

    #[test]
    fn reencrypt_fails_whole_on_one_bad_row() {
        use crate::store::reencrypt;
        use zeroize::Zeroizing;

        let (_tmp, vault) = vault();
        vault.put_secret("root-change", "id", "new-list", b"fixture").unwrap();
        let old = vault.store.get_secret("root-change", "id", "new-list").unwrap();
        vault.record_command("valid").unwrap();
        vault.store.conn.execute("INSERT INTO commands (id, line) VALUES ('bad', x'ff')", []).unwrap();
        let tx = vault.store.conn.unchecked_transaction().unwrap();
        let next = Zeroizing::new([42; 32]);
        assert!(reencrypt(&tx, vault.vault_id(), vault.key().unwrap(), &next).is_err());
        drop(tx);
        assert_eq!(vault.store.get_secret("root-change", "id", "new-list").unwrap(), old);
        vault.store.conn.execute("DELETE FROM commands WHERE id = 'bad'", []).unwrap();
        assert_eq!(vault.list_commands().unwrap()[0].line, "valid");
    }

    #[test]
    fn check_sealed_reports_an_unopenable_row() {
        use crate::store::check_sealed;

        let (_tmp, vault) = vault();
        vault.put_secret("root-change", "id", "new-root", b"fixture").unwrap();
        vault.record_command("valid").unwrap();
        let check = || check_sealed(&vault.store, vault.vault_id(), vault.key().unwrap());
        vault.store.conn.pragma_update(None, "query_only", true).unwrap();
        check().unwrap();
        vault.store.conn.pragma_update(None, "query_only", false).unwrap();
        vault.store.conn.execute("UPDATE commands SET id = replace(id, '-', '')", []).unwrap();
        assert!(check().is_err());
        vault.clear_commands().unwrap();
        vault.store.conn.execute("UPDATE secrets SET field = 'other'", []).unwrap();
        assert!(check().is_err());
    }

    #[test]
    fn the_walk_drops_an_unopenable_recent_path_and_keeps_the_rest() {
        use crate::store::{check_sealed, reencrypt};
        use zeroize::Zeroizing;

        let (_tmp, mut vault) = vault();
        let connection = vault.create_connection(crate::testing::draft("a", "host.example")).unwrap().id;
        vault.record_recent_paths(connection, &[(true, "/kept".into())]).unwrap();
        let insert_bad = |vault: &Vault| {
            vault
                .store
                .conn
                .execute(
                    "INSERT INTO recent_paths (id, connection, folder, used_at, path) VALUES ('bad', ?1, 0, 0, x'ff')",
                    [connection.to_string()],
                )
                .unwrap()
        };
        let rows = |vault: &Vault| -> i64 { vault.store.conn.query_row("SELECT count(*) FROM recent_paths", [], |row| row.get(0)).unwrap() };
        insert_bad(&vault);
        check_sealed(&vault.store, vault.vault_id(), vault.key().unwrap()).unwrap();
        assert_eq!(rows(&vault), 1);
        insert_bad(&vault);
        let next = Zeroizing::new([42; 32]);
        let tx = vault.store.conn.unchecked_transaction().unwrap();
        reencrypt(&tx, vault.vault_id(), vault.key().unwrap(), &next).unwrap();
        tx.commit().unwrap();
        assert_eq!(rows(&vault), 1);
        vault.vault_key = Some(next);
        assert_eq!(vault.list_recent_paths().unwrap()[0].path, "/kept");
    }

    #[test]
    fn secret_round_trip_rejects_relocated_blobs_and_keeps_plaintext_off_disk() {
        let (tmp, vault) = vault();
        assert!(vault.get_secret("host", "h1", "password").unwrap().is_none());
        vault.put_secret("host", "h1", "password", b"hunter2").unwrap();
        assert_eq!(
            vault.get_secret("host", "h1", "password").unwrap().as_deref().map(Vec::as_slice),
            Some(&b"hunter2"[..])
        );

        Connection::open(tmp.path().join(DB_FILE))
            .unwrap()
            .execute(
                "INSERT INTO secrets SELECT record_type, 'h2', field, blob, updated_at FROM secrets WHERE record_id = 'h1'",
                [],
            )
            .unwrap();
        assert!(matches!(
            vault.get_secret("host", "h2", "password"),
            Err(VaultError::Crypto(EnvelopeError::Auth))
        ));
        vault.delete_secret("host", "h1", "password").unwrap();
        assert!(vault.get_secret("host", "h1", "password").unwrap().is_none());
        let marker = b"PLAINTEXT-MARKER-123";
        vault.put_secret("host", "h1", "password", marker).unwrap();
        for name in [DB_FILE.to_owned(), format!("{DB_FILE}-wal")] {
            let bytes = fs::read(tmp.path().join(&name)).unwrap();
            assert!(!bytes.windows(marker.len()).any(|w| w == marker), "{name}");
        }
    }
}
