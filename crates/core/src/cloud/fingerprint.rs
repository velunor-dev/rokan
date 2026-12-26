//! Exclude local sessions, recent_paths, host_info, bench_results and tool_calls. Connecting also
//! touches connections.last_used_at and tool use touches last_used_at and
//! updated_at on access_keys and platform_secrets. Hash the remaining fields,
//! including access policy and audit_key. Export stamps the device ID without editing user data.
//! Lengths and SQLite type tags separate arbitrary binary values.

use crate::vault::open::{Vault, VaultError};
use rusqlite::types::ValueRef;
use sha2::{Digest, Sha256};

fn bytes(hash: &mut Sha256, value: &[u8]) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value);
}

impl Vault {
    pub fn content_fingerprint(&self, prefs: &[u8]) -> Result<[u8; 32], VaultError> {
        self.key()?;
        let mut hash = Sha256::new();
        bytes(&mut hash, prefs);
        let conn = &self.store.conn;
        let mut tables = conn.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT GLOB 'sqlite_*' ORDER BY name")?;
        for table in tables.query_map([], |row| row.get::<_, String>(0))? {
            let table = table?;
            if matches!(table.as_str(), "recent_paths" | "host_info" | "bench_results" | "tool_calls") {
                continue;
            }
            hash.update([0]);
            bytes(&mut hash, table.as_bytes());
            let filter = match table.as_str() {
                "meta" => "WHERE key!='device_id'",
                "secrets" => "WHERE record_type!='cloud'",
                _ => "",
            };
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{}\" {filter} ORDER BY rowid", table.replace('"', "\"\"")))?;
            let columns: Vec<_> = stmt
                .column_names()
                .enumerate()
                .filter_map(|(i, name)| {
                    (!matches!(
                        (table.as_str(), name),
                        ("connections", "last_used_at") | ("access_keys" | "platform_secrets", "last_used_at" | "updated_at")
                    ))
                    .then_some(i)
                })
                .collect();
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                hash.update([1]);
                for &i in &columns {
                    match row.get_ref(i)? {
                        ValueRef::Null => hash.update([2]),
                        ValueRef::Integer(n) => {
                            hash.update([3]);
                            hash.update(n.to_be_bytes());
                        }
                        ValueRef::Real(n) => {
                            hash.update([4]);
                            hash.update(n.to_be_bytes());
                        }
                        ValueRef::Text(s) => {
                            hash.update([5]);
                            bytes(&mut hash, s);
                        }
                        ValueRef::Blob(s) => {
                            hash.update([6]);
                            bytes(&mut hash, s);
                        }
                    }
                }
            }
        }
        Ok(hash.finalize().into())
    }
}
