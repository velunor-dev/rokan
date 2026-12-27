//! Encrypted records of what hosts and domains cost and when they expire.
//!
//! Each entry is JSON sealed under its row id. New fields need `#[serde(default)]`, because older
//! rows are never rewritten. One unreadable row fails the whole list. Rows keep the order in which
//! they were added.
//! A cloud backup is uploaded whenever the content changes, and sealing the same entry again changes
//! it, so an entry equal to the stored one is not written.
//! Debug output leaves out names, vendors, prices and notes.
//! Deleting a host keeps its costs and only takes the host out of them. That needs the key only when
//! there are costs.

use std::fmt;

use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::connections::uuid_at;
use crate::store::StoreError;
use crate::vault::envelope::EnvelopeError;
use crate::vault::open::{Vault, VaultError, random_uuid};
use crate::vault::secrets::{FIELD_ENTRY, RECORD_COST};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub id: Uuid,
    pub entry: CostEntry,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct CostEntry {
    pub kind: CostKind,
    pub name: String,
    pub hosts: Vec<Uuid>,
    pub vendor: String,
    pub price: Option<Price>,
    pub cycle: Cycle,
    pub due: Option<Due>,
    pub pinned: bool,
    pub auto_renew: bool,
    pub notes: String,
    pub registry: Option<Registry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostKind {
    Host,
    Domain,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub minor: i64,
    pub currency: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cycle {
    Every { count: u16, unit: CycleUnit },
    Once,
    Usage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CycleUnit {
    Day,
    Month,
    Year,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Due {
    pub start: Date,
    pub renewed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expires {
    At(Timestamp),
    On(Date),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Active,
    AutoRenewed,
    Redemption,
    PendingDelete,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub expires: Option<Expires>,
    pub registrar: Option<String>,
    pub phase: Phase,
    pub held: Option<Expires>,
    pub confirmed: Option<Expires>,
}

impl fmt::Debug for CostEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CostEntry").field("kind", &self.kind).finish_non_exhaustive()
    }
}

impl fmt::Debug for Price {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Price").finish_non_exhaustive()
    }
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry").field("phase", &self.phase).finish_non_exhaustive()
    }
}

impl Vault {
    pub fn costs(&self) -> Result<Vec<Cost>, VaultError> {
        self.key()?;
        self.open_costs(&self.active_store()?.conn)
    }

    pub fn save_costs(&self, costs: &[(Option<Uuid>, CostEntry)]) -> Result<Vec<Cost>, VaultError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let mut saved = Vec::with_capacity(costs.len());
        for (id, entry) in costs {
            let id = match *id {
                Some(id) => {
                    let blob: Vec<u8> = tx.query_row("SELECT entry FROM costs WHERE id = ?1", [id.to_string()], |row| row.get(0))?;
                    if self.open_cost(id, &blob)? != *entry {
                        self.update_cost(&tx, id, entry)?;
                    }
                    id
                }
                None => {
                    let id = random_uuid()?;
                    tx.execute(
                        "INSERT INTO costs (id, entry, updated_at) VALUES (?1, ?2, unixepoch())",
                        params![id.to_string(), self.seal_cost(id, entry)?],
                    )?;
                    id
                }
            };
            saved.push(Cost { id, entry: entry.clone() });
        }
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_cost(&self, id: Uuid) -> Result<(), VaultError> {
        self.active_store()?.conn.execute("DELETE FROM costs WHERE id = ?1", [id.to_string()])?;
        Ok(())
    }

    pub(crate) fn unlink_costs(&self, conn: &Connection, host: Uuid) -> Result<(), VaultError> {
        for Cost { id, mut entry } in self.open_costs(conn)? {
            if entry.hosts.contains(&host) {
                entry.hosts.retain(|h| *h != host);
                self.update_cost(conn, id, &entry)?;
            }
        }
        Ok(())
    }

    fn open_costs(&self, conn: &Connection) -> Result<Vec<Cost>, VaultError> {
        sealed_rows(conn)?
            .into_iter()
            .map(|(id, blob)| {
                Ok(Cost {
                    id,
                    entry: self.open_cost(id, &blob)?,
                })
            })
            .collect()
    }

    fn open_cost(&self, id: Uuid, blob: &[u8]) -> Result<CostEntry, VaultError> {
        let json = self.open_secret(RECORD_COST, &id.to_string(), FIELD_ENTRY, blob)?;
        serde_json::from_slice(&json).map_err(|_| EnvelopeError::Malformed.into())
    }

    fn seal_cost(&self, id: Uuid, entry: &CostEntry) -> Result<Vec<u8>, VaultError> {
        let json = serde_json::to_vec(entry).map_err(|_| EnvelopeError::Malformed)?;
        self.seal_secret(RECORD_COST, &id.to_string(), FIELD_ENTRY, &json)
    }

    fn update_cost(&self, conn: &Connection, id: Uuid, entry: &CostEntry) -> Result<(), VaultError> {
        conn.execute(
            "UPDATE costs SET entry = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![id.to_string(), self.seal_cost(id, entry)?],
        )?;
        Ok(())
    }
}

fn sealed_rows(conn: &Connection) -> Result<Vec<(Uuid, Vec<u8>)>, StoreError> {
    let mut stmt = conn.prepare("SELECT id, entry FROM costs ORDER BY rowid")?;
    let rows = stmt.query_map([], |row| Ok((uuid_at(row, 0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
#[path = "costs_tests.rs"]
mod tests;
