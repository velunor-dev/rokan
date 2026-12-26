//! Metadata and grants remain available while locked. Ordered variable names identify encrypted
//! fields, so replacing the metadata and all fields must commit together. A missing field fails
//! the entire read. Access key grants follow the secret ID across edits. The form checks with the same
//! rules, so that what it accepts can be saved.

use std::fmt;

use rusqlite::{Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::access::{AccessKey, DesktopTier, Scope, Tier};
use crate::connections::{json_at, uuid_at};
use crate::store::StoreError;
use crate::vault::open::{Vault, VaultError, random_uuid};
use crate::vault::secrets::RECORD_PLATFORM_SECRET;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Cloudflare,
    Aws,
    Spaceship,
    Github,
    Other,
}

impl Platform {
    fn name(self) -> &'static str {
        match self {
            Self::Cloudflare => "cloudflare",
            Self::Aws => "aws",
            Self::Spaceship => "spaceship",
            Self::Github => "github",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformSecret {
    pub id: Uuid,
    pub name: String,
    pub platform: Platform,
    pub note: String,
    pub vars: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_used_at: Option<i64>,
}

pub struct SecretDraft {
    pub name: String,
    pub platform: Platform,
    pub note: String,
    pub vars: Vec<(String, Zeroizing<String>)>,
}

impl fmt::Debug for SecretDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretDraft").finish_non_exhaustive()
    }
}

pub const VARS_LIMIT: usize = 32;
const VALUE_LIMIT: usize = 16 * 1024;

pub fn valid_name(name: &str) -> bool {
    (1..=63).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn valid_var(name: &str) -> bool {
    !name.is_empty() && !name.as_bytes()[0].is_ascii_digit() && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

pub fn valid_value(value: &[u8]) -> bool {
    value.len() <= VALUE_LIMIT && !value.contains(&0)
}

const COLUMNS: &str = "id, name, platform, note, vars, created_at, updated_at, last_used_at";

fn secret_row(row: &Row) -> rusqlite::Result<PlatformSecret> {
    Ok(PlatformSecret {
        id: uuid_at(row, 0)?,
        name: row.get(1)?,
        platform: match row.get_ref(2)?.as_str()? {
            "cloudflare" => Platform::Cloudflare,
            "aws" => Platform::Aws,
            "spaceship" => Platform::Spaceship,
            "github" => Platform::Github,
            "other" => Platform::Other,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        note: row.get(3)?,
        vars: json_at(row, 4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        last_used_at: row.get(7)?,
    })
}

fn validate_vars(names: &[impl AsRef<str>]) -> Result<(), StoreError> {
    if names.len() > VARS_LIMIT {
        return Err(StoreError::Malformed);
    }
    for (i, name) in names.iter().enumerate() {
        let name = name.as_ref();
        if !valid_var(name) || names[..i].iter().any(|other| other.as_ref() == name) {
            return Err(StoreError::Malformed);
        }
    }
    Ok(())
}

impl Vault {
    pub fn create_platform_secret(&self, draft: &SecretDraft) -> Result<PlatformSecret, VaultError> {
        self.save_platform_secret(None, draft)
    }

    pub fn update_platform_secret(&self, id: Uuid, draft: &SecretDraft) -> Result<(), VaultError> {
        self.save_platform_secret(Some(id), draft)?;
        Ok(())
    }

    fn save_platform_secret(&self, id: Option<Uuid>, draft: &SecretDraft) -> Result<PlatformSecret, VaultError> {
        self.key()?;
        if !valid_name(&draft.name) || !draft.vars.iter().all(|(_, value)| valid_value(value.as_bytes())) {
            return Err(StoreError::Malformed.into());
        }
        let vars: Vec<_> = draft.vars.iter().map(|(name, _)| name).collect();
        validate_vars(&vars)?;
        let vars = serde_json::to_string(&vars).map_err(|_| StoreError::Malformed)?;
        let (id, sql) = match id {
            None => (
                random_uuid()?,
                "INSERT INTO platform_secrets (id,name,platform,note,vars,created_at,updated_at)
                 VALUES (?1,?2,?3,?4,?5,unixepoch(),unixepoch())",
            ),
            Some(id) => (
                id,
                "UPDATE platform_secrets SET name=?2,platform=?3,note=?4,vars=?5,updated_at=unixepoch() WHERE id=?1",
            ),
        };
        let id = id.to_string();
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let secret = tx
            .query_row(
                &format!("{sql} RETURNING {COLUMNS}"),
                params![id, draft.name, draft.platform.name(), draft.note, vars],
                secret_row,
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(code, _) if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => StoreError::Malformed,
                _ => StoreError::from(e),
            })?;
        tx.execute("DELETE FROM secrets WHERE record_type=?1 AND record_id=?2", params![RECORD_PLATFORM_SECRET, id])?;
        for (field, value) in &draft.vars {
            self.put_secret(RECORD_PLATFORM_SECRET, &id, field, value.as_bytes())?;
        }
        tx.commit()?;
        Ok(secret)
    }

    pub fn delete_platform_secret(&self, id: Uuid) -> Result<(), VaultError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let id = id.to_string();
        tx.execute("DELETE FROM platform_secrets WHERE id=?1", [&id])?;
        tx.execute("DELETE FROM secrets WHERE record_type=?1 AND record_id=?2", params![RECORD_PLATFORM_SECRET, id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_platform_secrets(&self) -> Result<Vec<PlatformSecret>, VaultError> {
        let mut stmt = self
            .active_store()?
            .conn
            .prepare(&format!("SELECT {COLUMNS} FROM platform_secrets ORDER BY rowid"))?;
        Ok(stmt.query_map([], secret_row)?.collect::<Result<_, _>>()?)
    }

    pub fn platform_secret_values(&self, id: Uuid) -> Result<Vec<(String, Zeroizing<String>)>, VaultError> {
        self.key()?;
        let id = id.to_string();
        let vars: Vec<String> = self
            .active_store()?
            .conn
            .query_row("SELECT vars FROM platform_secrets WHERE id=?1", [&id], |row| json_at(row, 0))?;
        validate_vars(&vars)?;
        vars.into_iter()
            .map(|field| {
                let bytes = self.get_secret(RECORD_PLATFORM_SECRET, &id, &field)?.ok_or(StoreError::Malformed)?;
                if !valid_value(&bytes) {
                    return Err(StoreError::Malformed.into());
                }
                let value = std::str::from_utf8(&bytes).map_err(|_| StoreError::Malformed)?;
                Ok((field, Zeroizing::new(value.to_owned())))
            })
            .collect()
    }

    pub fn create_access_key_with_secrets(
        &self,
        name: &str,
        tier: Tier,
        desktop: DesktopTier,
        scope: Scope,
        expires_at: Option<i64>,
        secrets: &[Uuid],
    ) -> Result<(AccessKey, Zeroizing<String>), VaultError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let (key, token) = self.create_access_key(name, tier, desktop, scope, expires_at)?;
        Self::commit_grants(tx, key.id, secrets)?;
        Ok((key, token))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_access_key_with_secrets(
        &self,
        id: Uuid,
        name: &str,
        tier: Tier,
        desktop: DesktopTier,
        scope: Scope,
        expires_at: Option<i64>,
        secrets: &[Uuid],
    ) -> Result<(), VaultError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        self.update_access_key(id, name, tier, desktop, scope, expires_at)?;
        Self::commit_grants(tx, id, secrets)
    }

    pub fn set_key_secrets(&self, key_id: Uuid, secrets: &[Uuid]) -> Result<(), VaultError> {
        Self::commit_grants(self.active_store()?.conn.unchecked_transaction()?, key_id, secrets)
    }

    fn commit_grants(tx: rusqlite::Transaction<'_>, key_id: Uuid, secrets: &[Uuid]) -> Result<(), VaultError> {
        let key = key_id.to_string();
        tx.execute("DELETE FROM access_key_secrets WHERE key_id=?1", [&key])?;
        for id in secrets {
            tx.execute(
                "INSERT INTO access_key_secrets (key_id, secret_id) VALUES (?1, ?2)",
                params![key, id.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn key_secrets(&self, key_id: Uuid) -> Result<Vec<Uuid>, VaultError> {
        let mut stmt = self
            .active_store()?
            .conn
            .prepare("SELECT secret_id FROM access_key_secrets WHERE key_id=?1 ORDER BY rowid")?;
        Ok(stmt.query_map([key_id.to_string()], |row| uuid_at(row, 0))?.collect::<Result<_, _>>()?)
    }

    pub fn keys_using_secret(&self, id: Uuid) -> Result<Vec<Uuid>, VaultError> {
        let mut stmt = self
            .active_store()?
            .conn
            .prepare("SELECT key_id FROM access_key_secrets WHERE secret_id=?1 ORDER BY rowid")?;
        Ok(stmt.query_map([id.to_string()], |row| uuid_at(row, 0))?.collect::<Result<_, _>>()?)
    }

    pub fn touch_platform_secret(&self, id: Uuid, at: i64) -> Result<(), VaultError> {
        self.active_store()?.conn.execute(
            "UPDATE platform_secrets SET last_used_at=?2, updated_at=unixepoch() WHERE id=?1 AND (last_used_at IS NULL OR last_used_at < ?2)",
            params![id.to_string(), at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
