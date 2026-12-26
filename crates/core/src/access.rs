//! Access keys are looked up by SHA-256 of the complete token even while locked. Only creation
//! returns the token. Verification is read-only. A recorded call updates last use.
//! Coverage excludes revoked keys. Resolve group ancestry at use time,
//! including the connection's own group. A target edit pauses every key covering the saved
//! profile until explicitly confirmed. Repeated edits preserve the first pause time.
//! Boolean authorization checks fail closed on storage errors. Profile writes propagate errors.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::connections::{json_at, opt_uuid_at, uuid_at};
use crate::store::StoreError;
use crate::vault::open::{Vault, VaultError, random_uuid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    ReadOnly,
    Full,
}

impl Tier {
    fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Full => "full",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopTier {
    None,
    View,
    Control,
}

impl DesktopTier {
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::View => "view",
            Self::Control => "control",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Groups(Vec<Uuid>),
    Connections(Vec<Uuid>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessKey {
    pub id: Uuid,
    pub name: String,
    pub prefix: String,
    pub tier: Tier,
    pub desktop: DesktopTier,
    pub scope: Scope,
    pub expires_at: Option<i64>,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
    pub paused: bool,
    pub last_used_at: Option<i64>,
    pub max_concurrent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessError {
    Unknown,
    Expired,
    Revoked,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pause {
    pub key_id: Uuid,
    pub connection_id: Uuid,
    pub since: i64,
}

const COLUMNS: &str = "id, name, prefix, tier, scope, expires_at, created_at, revoked_at, last_used_at, max_concurrent, paused_at IS NOT NULL, desktop";

fn key_row(row: &Row) -> rusqlite::Result<AccessKey> {
    Ok(AccessKey {
        id: uuid_at(row, 0)?,
        name: row.get(1)?,
        prefix: row.get(2)?,
        tier: match row.get_ref(3)?.as_str()? {
            "read_only" => Tier::ReadOnly,
            "full" => Tier::Full,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        scope: json_at(row, 4)?,
        expires_at: row.get(5)?,
        created_at: row.get(6)?,
        revoked_at: row.get(7)?,
        last_used_at: row.get(8)?,
        max_concurrent: row.get(9)?,
        paused: row.get(10)?,
        desktop: match row.get_ref(11)?.as_str()? {
            "none" => DesktopTier::None,
            "view" => DesktopTier::View,
            "control" => DesktopTier::Control,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
    })
}

fn keys(conn: &Connection) -> rusqlite::Result<Vec<AccessKey>> {
    conn.prepare(&format!("SELECT {COLUMNS} FROM access_keys ORDER BY rowid"))?
        .query_map([], key_row)?
        .collect()
}

fn group_of(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<Uuid>> {
    conn.query_row("SELECT group_id FROM connections WHERE id = ?1", [id.to_string()], |row| opt_uuid_at(row, 0))
}

fn ancestors(conn: &Connection, group: Option<Uuid>) -> rusqlite::Result<Vec<Uuid>> {
    let Some(group) = group else { return Ok(Vec::new()) };
    conn.prepare(
        "WITH RECURSIVE path(id, parent) AS (
             SELECT id, parent FROM connection_groups WHERE id = ?1
             UNION SELECT g.id, g.parent FROM connection_groups g JOIN path ON g.id = path.parent
         ) SELECT id FROM path",
    )?
    .query_map([group.to_string()], |row| uuid_at(row, 0))?
    .collect()
}

impl Scope {
    fn covers(&self, connection: Option<Uuid>, path: &[Uuid]) -> bool {
        match self {
            Self::Groups(groups) => path.iter().any(|id| groups.contains(id)),
            Self::Connections(ids) => connection.is_some_and(|id| ids.contains(&id)),
        }
    }
}

fn covering(conn: &Connection, connection: Option<Uuid>, group: Option<Uuid>) -> rusqlite::Result<Vec<AccessKey>> {
    let path = ancestors(conn, group)?;
    let mut keys = keys(conn)?;
    keys.retain(|key| key.revoked_at.is_none() && key.scope.covers(connection, &path));
    Ok(keys)
}

pub(crate) fn pause_covering(conn: &Connection, id: Uuid) -> rusqlite::Result<()> {
    for key in covering(conn, Some(id), group_of(conn, id)?)? {
        conn.execute(
            "INSERT INTO access_key_pauses VALUES (?1, ?2, unixepoch()) ON CONFLICT(key_id, connection_id) DO NOTHING",
            params![key.id.to_string(), id.to_string()],
        )?;
    }
    Ok(())
}

impl Vault {
    pub fn create_access_key(
        &self,
        name: &str,
        tier: Tier,
        desktop: DesktopTier,
        scope: Scope,
        expires_at: Option<i64>,
    ) -> Result<(AccessKey, Zeroizing<String>), VaultError> {
        let mut bytes = Zeroizing::new([0; 32]);
        getrandom::fill(&mut *bytes).map_err(|_| VaultError::Rng)?;
        let mut secret = Zeroizing::new(String::with_capacity(46));
        secret.push_str("rk_");
        URL_SAFE_NO_PAD.encode_string(bytes.as_slice(), &mut secret);
        let hash = Sha256::digest(secret.as_bytes());
        let scope = serde_json::to_string(&scope).map_err(|_| StoreError::Malformed)?;
        let key = self.active_store()?.conn.query_row(
            &format!(
                "INSERT INTO access_keys (id, name, hash, prefix, tier, desktop, scope, expires_at, created_at, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, unixepoch(), unixepoch()) RETURNING {COLUMNS}"
            ),
            params![
                random_uuid()?.to_string(),
                name,
                hash.as_slice(),
                &secret[3..11],
                tier.name(),
                desktop.name(),
                scope,
                expires_at
            ],
            key_row,
        )?;
        Ok((key, secret))
    }

    pub fn update_access_key(&self, id: Uuid, name: &str, tier: Tier, desktop: DesktopTier, scope: Scope, expires_at: Option<i64>) -> Result<(), VaultError> {
        let scope = serde_json::to_string(&scope).map_err(|_| StoreError::Malformed)?;
        self.active_store()?.conn.execute(
            "UPDATE access_keys SET name=?2, tier=?3, desktop=?4, scope=?5, expires_at=?6, updated_at=unixepoch() WHERE id=?1",
            params![id.to_string(), name, tier.name(), desktop.name(), scope, expires_at],
        )?;
        Ok(())
    }

    pub fn revoke_access_key(&self, id: Uuid) -> Result<(), VaultError> {
        self.active_store()?.conn.execute(
            "UPDATE access_keys SET revoked_at=unixepoch(), updated_at=unixepoch() WHERE id=?1 AND revoked_at IS NULL",
            [id.to_string()],
        )?;
        Ok(())
    }

    pub fn list_access_keys(&self) -> Result<Vec<AccessKey>, VaultError> {
        Ok(keys(&self.active_store()?.conn)?)
    }

    pub fn verify_access_key(&self, secret: &str, now: i64) -> Result<AccessKey, AccessError> {
        let store = self.active_store().map_err(|_| AccessError::Unknown)?;
        let key = store
            .conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM access_keys WHERE hash=?1"),
                [Sha256::digest(secret.as_bytes()).as_slice()],
                key_row,
            )
            .map_err(|_| AccessError::Unknown)?;
        if key.revoked_at.is_some() {
            Err(AccessError::Revoked)
        } else if key.paused {
            Err(AccessError::Paused)
        } else if key.expires_at.is_some_and(|at| at <= now) {
            Err(AccessError::Expired)
        } else {
            Ok(key)
        }
    }

    pub fn resume_keys(&self, ids: &[Uuid]) -> Result<(), VaultError> {
        let tx = self.active_store()?.immediate_transaction()?;
        for id in ids {
            tx.execute("UPDATE access_keys SET paused_at=NULL WHERE id=?1 AND revoked_at IS NULL", [id.to_string()])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn resume_all_keys(&self) -> Result<(), VaultError> {
        self.active_store()?
            .conn
            .execute("UPDATE access_keys SET paused_at=NULL WHERE paused_at IS NOT NULL AND revoked_at IS NULL", [])?;
        Ok(())
    }

    pub fn key_covers(&self, key: &AccessKey, connection: Uuid) -> bool {
        if key.revoked_at.is_some() || key.paused {
            return false;
        }
        let Ok(store) = self.active_store() else { return false };
        group_of(&store.conn, connection)
            .and_then(|group| ancestors(&store.conn, group))
            .is_ok_and(|path| key.scope.covers(Some(connection), &path))
    }

    /// Changes whenever hosts, groups or pauses did. Look again with the vault locked.
    pub fn reach_changes(&self) -> watch::Receiver<()> {
        self.store.reach.subscribe()
    }

    pub fn keys_covering_group(&self, group: Uuid) -> Result<Vec<AccessKey>, VaultError> {
        Ok(covering(&self.active_store()?.conn, None, Some(group))?)
    }

    pub fn keys_covering_connection(&self, connection: Uuid) -> Result<Vec<AccessKey>, VaultError> {
        let conn = &self.active_store()?.conn;
        Ok(covering(conn, Some(connection), group_of(conn, connection)?)?)
    }

    pub fn paused(&self, key_id: Uuid, connection: Uuid) -> bool {
        let Ok(store) = self.active_store() else { return true };
        store
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM access_key_pauses WHERE key_id=?1 AND connection_id=?2)",
                params![key_id.to_string(), connection.to_string()],
                |r| r.get(0),
            )
            .unwrap_or(true)
    }

    pub fn list_pauses(&self) -> Result<Vec<Pause>, VaultError> {
        let mut stmt = self
            .active_store()?
            .conn
            .prepare("SELECT key_id, connection_id, since FROM access_key_pauses ORDER BY rowid")?;
        let rows = stmt.query_map([], |r| {
            Ok(Pause {
                key_id: uuid_at(r, 0)?,
                connection_id: uuid_at(r, 1)?,
                since: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn confirm_pause(&self, key_id: Uuid, connection: Uuid) -> Result<(), VaultError> {
        self.active_store()?.conn.execute(
            "DELETE FROM access_key_pauses WHERE key_id=?1 AND connection_id=?2",
            params![key_id.to_string(), connection.to_string()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::AuthRef;
    use crate::testing::{draft, draft_of, vault};

    #[test]
    fn key_secret_shown_once_and_hash_only_stored() {
        let (tmp, mut v) = vault();
        let (key, secret) = v
            .create_access_key("read", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), None)
            .unwrap();
        let encoded = secret.strip_prefix("rk_").unwrap();
        assert_eq!(encoded.len(), 43);
        assert_eq!(URL_SAFE_NO_PAD.decode(encoded).unwrap().len(), 32);
        assert_eq!(key.prefix, &encoded[..8]);
        assert_eq!(key.max_concurrent, 4);
        assert_eq!(v.list_access_keys().unwrap(), std::slice::from_ref(&key));
        let hash: Vec<u8> = v.store.conn.query_row("SELECT hash FROM access_keys", [], |row| row.get(0)).unwrap();
        assert_eq!(hash, Sha256::digest(secret.as_bytes()).as_slice());
        let path = tmp.path().join("copy.sqlite");
        v.store.snapshot_to(&path).unwrap();
        let db = std::fs::read(path).unwrap();
        assert!(!db.windows(secret.len()).any(|s| s == secret.as_bytes()));
        v.clear_key();
        assert_eq!(v.verify_access_key(&secret, 42).unwrap(), key);
    }

    #[test]
    fn every_write_that_changes_the_reach_is_told() {
        let (_tmp, v) = vault();
        let auth = v.generate_ed25519("deployed").unwrap().id;
        let jump = v.create_connection(draft("jump", "jump.example")).unwrap();
        let group = v.create_group(None, "group").unwrap().id;
        let mut changes = v.reach_changes();
        let mut told = || {
            let told = changes.has_changed().unwrap();
            changes.mark_unchanged();
            told
        };
        v.move_ssh_port(jump.id, jump.revision, 2222, None).unwrap();
        assert!(told());
        let moved = v.get_connection(jump.id).unwrap().unwrap();
        assert!(v.promote_auth_key(jump.id, moved.revision, auth).unwrap() && told());
        v.move_group(group, None).unwrap();
        assert!(told());
        v.delete_group(group).unwrap();
        assert!(told());
        assert!(v.move_ssh_port(jump.id, 1, 22, None).is_err() && !told());
        v.list_connections().unwrap();
        v.create_access_key("read", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), None)
            .unwrap();
        assert!(!told());
        v.delete_connection(jump.id).unwrap();
        assert!(told());
    }

    #[test]
    fn verify_rejects_unknown_expired_revoked() {
        let (_tmp, v) = vault();
        let (key, secret) = v
            .create_access_key("read", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), Some(42))
            .unwrap();
        assert_eq!(v.verify_access_key("missing", 41), Err(AccessError::Unknown));
        assert_eq!(v.verify_access_key(&secret, 41).unwrap(), key);
        assert_eq!(v.verify_access_key(&secret, 42), Err(AccessError::Expired));
        v.update_access_key(key.id, "new", Tier::Full, DesktopTier::None, Scope::Connections(vec![]), None)
            .unwrap();
        let updated = v.verify_access_key(&secret, 42).unwrap();
        assert_eq!(
            (updated.name.as_str(), updated.tier, updated.scope),
            ("new", Tier::Full, Scope::Connections(vec![]))
        );
        v.revoke_access_key(key.id).unwrap();
        assert_eq!(v.verify_access_key(&secret, 43), Err(AccessError::Revoked));
    }

    #[test]
    fn a_read_only_key_cannot_operate() {
        let (_tmp, v) = vault();
        let scope = Scope::Groups(vec![]);
        assert!(v.create_access_key("read", Tier::ReadOnly, DesktopTier::Control, scope.clone(), None).is_err());
        assert!(v.list_access_keys().unwrap().is_empty());
        let (key, _) = v.create_access_key("full", Tier::Full, DesktopTier::Control, scope.clone(), None).unwrap();
        assert!(
            v.update_access_key(key.id, "read", Tier::ReadOnly, DesktopTier::Control, scope.clone(), None)
                .is_err()
        );
        assert_eq!(v.list_access_keys().unwrap(), std::slice::from_ref(&key));
        v.update_access_key(key.id, "read", Tier::ReadOnly, DesktopTier::View, scope, None).unwrap();
        assert_eq!(v.list_access_keys().unwrap()[0].desktop, DesktopTier::View);
    }

    #[test]
    fn covers_groups_dynamically_with_subgroups() {
        let (_tmp, v) = vault();
        let parent = v.create_group(None, "parent").unwrap().id;
        let (key, _) = v
            .create_access_key("group", Tier::Full, DesktopTier::None, Scope::Groups(vec![parent]), None)
            .unwrap();
        let child = v.create_group(Some(parent), "child").unwrap().id;
        let mut d = draft("web", "web.example");
        d.group = Some(child);
        let id = v.create_connection(d).unwrap().id;
        assert!(v.key_covers(&key, id));
        assert_eq!(v.keys_covering_group(child).unwrap(), std::slice::from_ref(&key));
        assert_eq!(v.keys_covering_connection(id).unwrap(), std::slice::from_ref(&key));
        v.move_group(child, None).unwrap();
        assert!(!v.key_covers(&key, id));
        assert!(v.keys_covering_connection(id).unwrap().is_empty());
    }

    #[test]
    fn profile_change_pauses_covering_keys() {
        let (_tmp, v) = vault();
        let group = v.create_group(None, "web").unwrap().id;
        let (all, _) = v
            .create_access_key("group", Tier::Full, DesktopTier::None, Scope::Groups(vec![group]), None)
            .unwrap();
        let hop = v.create_connection(draft("hop", "hop.example")).unwrap();
        let mut d = draft("web", "web.example");
        d.group = Some(group);
        let id = v.create_connection(d.clone()).unwrap().id;
        let (key, _) = v
            .create_access_key("direct", Tier::ReadOnly, DesktopTier::None, Scope::Connections(vec![id]), None)
            .unwrap();
        let (other, _) = v
            .create_access_key("other", Tier::ReadOnly, DesktopTier::None, Scope::Connections(vec![hop.id]), None)
            .unwrap();
        d.notes = "edited".into();
        d.options.forward_agent = true;
        v.update_connection(id, d.clone()).unwrap();
        assert!(v.list_pauses().unwrap().is_empty());
        for field in 0..5 {
            match field {
                0 => d.host = "changed.example".into(),
                1 => d.port = 2222,
                2 => d.user = "deploy".into(),
                3 => d.auth = vec![AuthRef::Agent],
                _ => d.jump = vec![hop.id],
            }
            v.update_connection(id, d.clone()).unwrap();
            assert_eq!(v.list_pauses().unwrap().len(), 2);
            assert!(!v.paused(other.id, id));
            for k in [all.id, key.id] {
                assert!(v.paused(k, id));
                v.confirm_pause(k, id).unwrap();
                assert!(!v.paused(k, id));
            }
        }
    }

    #[test]
    fn auth_promotion_and_pause_are_atomic() {
        let (_tmp, v) = vault();
        let p = v.create_connection(draft("web", "web.example")).unwrap();
        let (key, _) = v
            .create_access_key("direct", Tier::Full, DesktopTier::None, Scope::Connections(vec![p.id]), None)
            .unwrap();
        let auth = v.generate_ed25519("test").unwrap().id;
        assert!(v.promote_auth_key(p.id, p.revision, auth).unwrap());
        assert!(v.paused(key.id, p.id));
        v.confirm_pause(key.id, p.id).unwrap();
        let current = v.get_connection(p.id).unwrap().unwrap();
        let mut d = draft_of(&current);
        d.port += 1;
        v.store
            .conn
            .execute_batch("CREATE TRIGGER fail BEFORE INSERT ON access_key_pauses BEGIN SELECT RAISE(ABORT,'fail'); END;")
            .unwrap();
        assert!(v.update_connection(p.id, d).is_err());
        assert_eq!(v.get_connection(p.id).unwrap().unwrap(), current);
    }
    #[test]
    fn revoked_keys_do_not_cover_or_create_pauses() {
        let (_tmp, v) = vault();
        let group = v.create_group(None, "prod").unwrap().id;
        let mut profile = draft("test", "host");
        profile.group = Some(group);
        let id = v.create_connection(profile.clone()).unwrap().id;
        let (key, _) = v
            .create_access_key("group", Tier::Full, DesktopTier::None, Scope::Groups(vec![group]), None)
            .unwrap();
        v.revoke_access_key(key.id).unwrap();
        assert!(v.keys_covering_group(group).unwrap().is_empty());
        assert!(v.keys_covering_connection(id).unwrap().is_empty());
        profile.port += 1;
        v.update_connection(id, profile).unwrap();
        assert!(v.list_pauses().unwrap().is_empty());
        assert_eq!(v.list_access_keys().unwrap().len(), 1);
    }
}
