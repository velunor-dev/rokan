//! Encrypted command history and the quick-command library.
//!
//! Authenticate the exact stored id spelling and require canonical UUIDs. Order by
//! explicit seq so clock changes and VACUUM cannot reorder history. An unreadable
//! row invalidates the entire history. Clearing must work without decrypting it.
//! Callers decide which lines are safe to record.

use rusqlite::{Connection, params};
use uuid::Uuid;

use crate::store::StoreError;
use crate::vault::envelope::EnvelopeError;
use crate::vault::open::{Vault, VaultError, random_uuid};
use crate::vault::secrets::{FIELD_LINE, RECORD_COMMAND};

pub const COMMAND_LIMIT: usize = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: Uuid,
    pub line: String,
}

impl Vault {
    pub fn quick_commands(&self) -> Result<Option<Vec<u8>>, VaultError> {
        Ok(self.get_secret("quick-commands", "local", "library")?.map(|bytes| bytes.to_vec()))
    }

    pub fn save_quick_commands(&self, bytes: &[u8]) -> Result<(), VaultError> {
        self.put_secret("quick-commands", "local", "library", bytes)
    }

    pub fn list_commands(&self) -> Result<Vec<Command>, VaultError> {
        self.key()?;
        self.open_commands(&self.active_store()?.conn)
    }

    pub fn record_command(&self, line: &str) -> Result<Vec<Command>, VaultError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let (removed, mut commands): (Vec<_>, Vec<_>) = self.open_commands(&tx)?.into_iter().partition(|c| c.line == line);
        let id = random_uuid()?;
        let blob = self.seal_secret(RECORD_COMMAND, &id.to_string(), FIELD_LINE, line.as_bytes())?;
        write(&tx, &removed, id, &blob)?;
        tx.commit()?;
        commands.insert(0, Command { id, line: line.to_owned() });
        commands.truncate(COMMAND_LIMIT);
        Ok(commands)
    }

    pub fn delete_command(&self, id: Uuid) -> Result<(), VaultError> {
        self.active_store()?.conn.execute("DELETE FROM commands WHERE id = ?1", [id.to_string()])?;
        Ok(())
    }

    pub fn clear_commands(&self) -> Result<(), VaultError> {
        self.active_store()?.conn.execute("DELETE FROM commands", [])?;
        Ok(())
    }

    fn open_commands(&self, conn: &Connection) -> Result<Vec<Command>, VaultError> {
        sealed_rows(conn)?
            .into_iter()
            .map(|(text, blob)| {
                let plaintext = self.open_secret(RECORD_COMMAND, &text, FIELD_LINE, &blob)?;
                let id = Uuid::try_parse(&text)
                    .ok()
                    .filter(|id| id.to_string() == text)
                    .ok_or(VaultError::Crypto(EnvelopeError::Auth))?;
                let line = std::str::from_utf8(&plaintext).map_err(|_| VaultError::Crypto(EnvelopeError::Malformed))?;
                Ok(Command { id, line: line.to_owned() })
            })
            .collect()
    }
}

fn sealed_rows(conn: &Connection) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
    let mut stmt = conn.prepare("SELECT id, line FROM commands ORDER BY seq DESC")?;
    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn write(conn: &Connection, removed: &[Command], id: Uuid, blob: &[u8]) -> Result<(), StoreError> {
    for command in removed {
        conn.execute("DELETE FROM commands WHERE id = ?1", [command.id.to_string()])?;
    }
    conn.execute("INSERT INTO commands (id, line) VALUES (?1, ?2)", params![id.to_string(), blob])?;
    conn.execute(
        "DELETE FROM commands WHERE seq NOT IN (SELECT seq FROM commands ORDER BY seq DESC LIMIT ?1)",
        [COMMAND_LIMIT],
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
    use crate::testing::vault;
    use crate::vault::open::OpenOutcome;

    fn lines(vault: &Vault) -> Vec<String> {
        vault.list_commands().unwrap().into_iter().map(|c| c.line).collect()
    }

    #[test]
    fn history_orders_deduplicates_and_clears_without_exposing_or_deleting_quick_commands() {
        let (dir, vault) = vault();
        vault.record_command("uname -a").unwrap();
        vault.record_command("df -h").unwrap();
        let returned: Vec<_> = vault.record_command("uptime").unwrap().into_iter().map(|c| c.line).collect();
        assert_eq!(returned, ["uptime", "df -h", "uname -a"]);
        assert_eq!(lines(&vault), returned);
        vault.clear_commands().unwrap();
        vault.record_command("a").unwrap();
        let b = vault.record_command("b").unwrap()[0].id;
        vault.delete_command(b).unwrap();
        vault.delete_command(b).unwrap();
        assert_eq!(lines(&vault), ["a"]);
        vault.clear_commands().unwrap();
        assert!(lines(&vault).is_empty());
        for line in ["df -h", "uptime", "df -h"] {
            vault.record_command(line).unwrap();
        }
        assert_eq!(lines(&vault), ["df -h", "uptime"]);
        for n in 0..COMMAND_LIMIT + 5 {
            vault.record_command(&format!("echo {n}")).unwrap();
        }
        let all = lines(&vault);
        assert_eq!(all.len(), COMMAND_LIMIT);
        assert_eq!(all[0], format!("echo {}", COMMAND_LIMIT + 4));
        assert!(all.iter().all(|line| line != "uptime" && line != "echo 4"));
        vault.save_quick_commands(b"example").unwrap();
        vault.clear_commands().unwrap();
        assert_eq!(vault.quick_commands().unwrap().unwrap(), b"example");
        let blob = vault.store.get_secret("quick-commands", "local", "library").unwrap().unwrap();
        assert!(!blob.windows(7).any(|bytes| bytes == b"example"));
        let marker = b"marker-7c1f-secret-line";
        vault.record_command(std::str::from_utf8(marker).unwrap()).unwrap();
        drop(vault);
        for entry in fs::read_dir(dir.path()).unwrap() {
            let path = entry.unwrap().path();
            let bytes = fs::read(&path).unwrap();
            assert!(!bytes.windows(marker.len()).any(|w| w == marker), "{path:?}");
        }
    }

    #[test]
    fn history_rejects_aliased_invalid_and_swapped_ciphertext_and_can_be_cleared() {
        let (_dir, vault) = vault();
        let id = vault.record_command("a").unwrap()[0].id;
        let conn = &vault.store.conn;
        let blob: Vec<u8> = conn
            .query_row("SELECT line FROM commands WHERE id = ?1", [id.to_string()], |row| row.get(0))
            .unwrap();
        conn.execute("INSERT INTO commands (id, line) VALUES (?1, ?2)", params![id.simple().to_string(), blob])
            .unwrap();
        assert!(vault.list_commands().is_err());
        vault.clear_commands().unwrap();
        assert!(lines(&vault).is_empty());
        let id = Uuid::from_u128(1).to_string();
        let blob = vault.seal_secret(RECORD_COMMAND, &id, FIELD_LINE, &[0xff, 0xfe]).unwrap();
        conn.execute("INSERT INTO commands (id, line) VALUES (?1, ?2)", params![id, blob]).unwrap();
        assert!(vault.list_commands().is_err());
        assert!(vault.record_command("x").is_err());
        vault.clear_commands().unwrap();
        assert!(lines(&vault).is_empty());
        vault.record_command("a").unwrap();
        vault.record_command("b").unwrap();

        let rows: Vec<(i64, Vec<u8>)> = conn
            .prepare("SELECT seq, line FROM commands")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for (row, (_, blob)) in rows.iter().zip(rows.iter().rev()) {
            conn.execute("UPDATE commands SET line = ?1 WHERE seq = ?2", params![blob, row.0]).unwrap();
        }
        assert!(vault.list_commands().is_err());
        assert!(vault.record_command("c").is_err());
        vault.clear_commands().unwrap();
        assert!(lines(&vault).is_empty());
        assert_eq!(vault.record_command("c").unwrap()[0].line, "c");
    }

    #[test]
    fn a_reset_vault_has_no_history() {
        let tmp = tempfile::tempdir().unwrap();
        let keys = Arc::new(MemoryKeyStore::new());
        let open = || Vault::open(DataDir::open(tmp.path()).unwrap(), keys.clone()).unwrap();
        let OpenOutcome::Ready(vault) = open() else { panic!("expected Ready") };
        vault.record_command("uptime").unwrap();
        drop(vault);
        keys.delete().unwrap();
        let OpenOutcome::RootMissing(orphan) = open() else {
            panic!("expected RootMissing")
        };
        drop(orphan.reset(None).unwrap());
        let OpenOutcome::Ready(vault) = open() else { panic!("expected Ready") };
        assert!(vault.list_commands().unwrap().is_empty());
    }
}
