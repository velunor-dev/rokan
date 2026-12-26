//! Persist port forwards independently of connection revisions and edit versions.
//! Local and dynamic listeners must stay on loopback. A remote bind is interpreted
//! by the server and may be empty. Require nonblank fixed targets and reject NUL
//! without imposing local hostname syntax on the destination.

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use uuid::Uuid;

use crate::connections::{ConnectionError, ConnectionField, load, uuid_at};
use crate::vault::open::{Vault, random_uuid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardKind {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardDraft {
    pub connection: Uuid,
    pub name: String,
    pub kind: ForwardKind,
    pub bind: String,
    pub port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub auto_start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub id: Uuid,
    pub draft: ForwardDraft,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Vault {
    pub fn list_forwards(&self) -> Result<Vec<Forward>, ConnectionError> {
        let mut stmt = self.active_store()?.conn.prepare(&format!("{SELECT_FORWARD} ORDER BY created_at, rowid"))?;
        let rows = stmt.query_map([], forward_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn save_forward(&self, id: Option<Uuid>, draft: ForwardDraft) -> Result<Forward, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let draft = validate(draft)?;
        if load(&tx, draft.connection)?.is_none() {
            return Err(ConnectionError::NotFound);
        }
        let id = match id {
            Some(id) if load_forward(&tx, id)?.is_none() => return Err(ConnectionError::NotFound),
            Some(id) => id,
            None => random_uuid()?,
        };
        tx.execute(
            "INSERT INTO forwards (id, connection, name, kind, bind, port, target_host, target_port, auto_start, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, unixepoch(), unixepoch())
             ON CONFLICT (id) DO UPDATE SET connection = excluded.connection, name = excluded.name, kind = excluded.kind,
                 bind = excluded.bind, port = excluded.port, target_host = excluded.target_host,
                 target_port = excluded.target_port, auto_start = excluded.auto_start, updated_at = excluded.updated_at",
            params![
                id.to_string(),
                draft.connection.to_string(),
                draft.name,
                draft.kind.as_str(),
                draft.bind,
                draft.port,
                draft.target_host,
                draft.target_port,
                draft.auto_start
            ],
        )?;
        let forward = load_forward(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        tx.commit()?;
        Ok(forward)
    }

    pub fn delete_forward(&self, id: Uuid) -> Result<(), ConnectionError> {
        if self.active_store()?.conn.execute("DELETE FROM forwards WHERE id = ?1", [id.to_string()])? == 0 {
            return Err(ConnectionError::NotFound);
        }
        Ok(())
    }
}

pub fn validate(mut draft: ForwardDraft) -> Result<ForwardDraft, ConnectionError> {
    if draft.port == 0 {
        return Err(ConnectionError::Invalid(ConnectionField::Port));
    }
    if draft.bind.contains('\0') || (draft.kind != ForwardKind::Remote && !matches!(draft.bind.as_str(), "127.0.0.1" | "::1")) {
        return Err(ConnectionError::Invalid(ConnectionField::Bind));
    }
    if draft.target_host.contains('\0') {
        return Err(ConnectionError::Invalid(ConnectionField::TargetHost));
    }
    if draft.kind == ForwardKind::Dynamic {
        draft.target_host.clear();
        draft.target_port = 0;
    } else if draft.target_host.trim().is_empty() {
        return Err(ConnectionError::Invalid(ConnectionField::TargetHost));
    } else if draft.target_port == 0 {
        return Err(ConnectionError::Invalid(ConnectionField::TargetPort));
    }
    draft.name = draft.name.trim().to_owned();
    Ok(draft)
}

impl ForwardKind {
    fn as_str(self) -> &'static str {
        match self {
            ForwardKind::Local => "local",
            ForwardKind::Remote => "remote",
            ForwardKind::Dynamic => "dynamic",
        }
    }
}

const SELECT_FORWARD: &str = "SELECT id, connection, name, kind, bind, port, target_host, target_port, auto_start, created_at, updated_at FROM forwards";

fn forward_row(row: &Row) -> rusqlite::Result<Forward> {
    Ok(Forward {
        id: uuid_at(row, 0)?,
        draft: ForwardDraft {
            connection: uuid_at(row, 1)?,
            name: row.get(2)?,
            kind: kind_at(row, 3)?,
            bind: row.get(4)?,
            port: row.get(5)?,
            target_host: row.get(6)?,
            target_port: row.get(7)?,
            auto_start: row.get(8)?,
        },
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn kind_at(row: &Row, idx: usize) -> rusqlite::Result<ForwardKind> {
    let text: String = row.get(idx)?;
    [ForwardKind::Local, ForwardKind::Remote, ForwardKind::Dynamic]
        .into_iter()
        .find(|kind| kind.as_str() == text)
        .ok_or_else(|| rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, format!("unknown forward kind {text}").into()))
}

fn load_forward(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<Forward>> {
    conn.query_row(&format!("{SELECT_FORWARD} WHERE id = ?1"), [id.to_string()], forward_row)
        .optional()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vault;

    fn connection(vault: &Vault, name: &str) -> Uuid {
        vault.create_connection(crate::testing::draft(name, &format!("{name}.example"))).unwrap().id
    }

    fn draft(connection: Uuid, kind: ForwardKind) -> ForwardDraft {
        ForwardDraft {
            connection,
            name: format!("{kind:?}"),
            kind,
            bind: "127.0.0.1".to_owned(),
            port: 8080,
            target_host: "db.internal".to_owned(),
            target_port: 5432,
            auto_start: false,
        }
    }

    fn with(base: &ForwardDraft, change: impl FnOnce(&mut ForwardDraft)) -> ForwardDraft {
        let mut draft = base.clone();
        change(&mut draft);
        draft
    }

    fn not_found<T: std::fmt::Debug>(result: Result<T, ConnectionError>) {
        assert!(matches!(result, Err(ConnectionError::NotFound)), "{result:?}");
    }

    #[test]
    fn forward_crud_roundtrip() {
        let (_tmp, vault) = vault();
        let c = connection(&vault, "c");
        let drafts = [
            draft(c, ForwardKind::Local),
            with(&draft(c, ForwardKind::Remote), |d| (d.bind, d.port, d.auto_start) = (String::new(), 9000, true)),
            with(&draft(c, ForwardKind::Dynamic), |d| {
                (d.bind, d.port, d.target_host, d.target_port) = ("::1".to_owned(), 1080, String::new(), 0)
            }),
        ];
        let saved = drafts.clone().map(|d| vault.save_forward(None, d).unwrap());
        assert_eq!(saved.clone().map(|f| f.draft), drafts);

        let second = saved[0].created_at;
        vault.store.conn.execute("UPDATE forwards SET created_at = ?1", params![second]).unwrap();
        let mut saved = saved.map(|f| Forward { created_at: second, ..f });
        assert_eq!(vault.list_forwards().unwrap(), saved);

        let renamed = with(&saved[1].draft, |d| (d.name, d.auto_start) = ("  tunnel  ".to_owned(), false));
        let renamed = vault.save_forward(Some(saved[1].id), renamed).unwrap();
        let expected = with(&saved[1].draft, |d| (d.name, d.auto_start) = ("tunnel".to_owned(), false));
        assert_eq!((renamed.id, renamed.created_at, &renamed.draft), (saved[1].id, second, &expected));
        saved[1] = renamed;
        assert_eq!(vault.list_forwards().unwrap(), saved);
        not_found(vault.save_forward(Some(Uuid::from_u128(77)), draft(c, ForwardKind::Local)));

        vault.delete_forward(saved[0].id).unwrap();
        assert_eq!(vault.list_forwards().unwrap(), saved[1..]);
        not_found(vault.delete_forward(saved[0].id));
    }

    #[test]
    fn forward_validation() {
        let c = Uuid::from_u128(1);
        let (local, remote, dynamic) = (draft(c, ForwardKind::Local), draft(c, ForwardKind::Remote), draft(c, ForwardKind::Dynamic));
        let cases = [
            (with(&local, |d| d.port = 0), "port"),
            (with(&remote, |d| d.port = 0), "port"),
            (with(&dynamic, |d| d.port = 0), "port"),
            (with(&local, |d| d.bind = "0.0.0.0".to_owned()), "bind"),
            (with(&dynamic, |d| d.bind = "localhost".to_owned()), "bind"),
            (with(&remote, |d| d.bind = "127.0.0.1\0".to_owned()), "bind"),
            (with(&local, |d| d.target_host = "db\0internal".to_owned()), "target host"),
            (with(&local, |d| d.target_host = " \t".to_owned()), "target host"),
            (with(&remote, |d| d.target_host = String::new()), "target host"),
            (with(&local, |d| d.target_port = 0), "target port"),
            (with(&remote, |d| d.target_port = 0), "target port"),
        ];
        for (bad, field) in cases {
            let result = validate(bad.clone());
            assert!(matches!(result, Err(ConnectionError::Invalid(f)) if f.as_str() == field), "{bad:?}: {result:?}");
        }

        let ipv6 = with(&local, |d| d.bind = "::1".to_owned());
        let anywhere = with(&remote, |d| d.bind = "0.0.0.0".to_owned());
        let unbound = with(&remote, |d| d.bind = String::new());
        let accepted = [
            (with(&ipv6, |d| d.name = "  db  ".to_owned()), with(&ipv6, |d| d.name = "db".to_owned())),
            (with(&anywhere, |d| d.name = "  ".to_owned()), with(&anywhere, |d| d.name = String::new())),
            (unbound.clone(), unbound),
            (dynamic.clone(), with(&dynamic, |d| (d.target_host, d.target_port) = (String::new(), 0))),
        ];
        for (draft, saved) in accepted {
            assert_eq!(validate(draft).unwrap(), saved);
        }
    }

    #[test]
    fn forward_lifecycle_respects_connection_identity_versions_and_deletion() {
        let (_tmp, vault) = vault();
        not_found(vault.save_forward(None, draft(Uuid::from_u128(77), ForwardKind::Local)));
        let rows: i64 = vault.store.conn.query_row("SELECT count(*) FROM forwards", [], |row| row.get(0)).unwrap();
        assert_eq!(rows, 0);

        let c = connection(&vault, "c");
        let versions = || {
            let profile = vault.get_connection(c).unwrap().unwrap();
            (profile.revision, profile.edit_version)
        };
        let before = versions();
        let saved = vault.save_forward(None, draft(c, ForwardKind::Local)).unwrap();
        assert_eq!(versions(), before);
        vault.save_forward(Some(saved.id), draft(c, ForwardKind::Remote)).unwrap();
        assert_eq!(versions(), before);
        vault.delete_forward(saved.id).unwrap();
        assert_eq!(versions(), before);

        let (a, b) = (connection(&vault, "a"), connection(&vault, "b"));
        vault.save_forward(None, draft(a, ForwardKind::Local)).unwrap();
        vault.save_forward(None, draft(a, ForwardKind::Dynamic)).unwrap();
        let kept = vault.save_forward(None, draft(b, ForwardKind::Remote)).unwrap();
        vault.delete_connection(a).unwrap();
        assert_eq!(vault.list_forwards().unwrap(), [kept]);
    }
}
