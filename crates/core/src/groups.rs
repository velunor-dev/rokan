//! Connection folder tree. Byte-exact sibling uniqueness makes import reuse
//! unambiguous. Import supplies parents found or created in the same transaction.
//! Deleting a group must reparent its children and connections atomically, refusing
//! name collisions. Moving connections invalidates editor versions only.

use rusqlite::{Connection, OptionalExtension, Row, params};
use uuid::Uuid;

use crate::connections::{ConnectionError, ConnectionField, opt_uuid_at, uuid_at};
use crate::vault::open::{Vault, random_uuid};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: Uuid,
    pub parent: Option<Uuid>,
    pub name: String,
    pub updated_at: i64,
}

impl Vault {
    pub fn list_groups(&self) -> Result<Vec<Group>, ConnectionError> {
        let mut stmt = self.active_store()?.conn.prepare(&format!("{SELECT_GROUP} ORDER BY created_at, rowid"))?;
        let rows = stmt.query_map([], group_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn create_group(&self, parent: Option<Uuid>, name: &str) -> Result<Group, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        check_name(name)?;
        if let Some(parent) = parent
            && !group_exists(&tx, parent)?
        {
            return Err(ConnectionError::Invalid(ConnectionField::Group));
        }
        if sibling(&tx, parent, name, None)? {
            return Err(ConnectionError::Invalid(ConnectionField::Group));
        }
        let id = random_uuid()?;
        tx.execute(
            "INSERT INTO connection_groups (id, parent, name, created_at, updated_at) VALUES (?1, ?2, ?3, unixepoch(), unixepoch())",
            params![id.to_string(), parent.map(|parent| parent.to_string()), name],
        )?;
        let group = load_group(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        tx.commit()?;
        Ok(group)
    }

    pub fn rename_group(&self, id: Uuid, name: &str) -> Result<Group, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let group = load_group(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        check_name(name)?;
        if sibling(&tx, group.parent, name, Some(id))? {
            return Err(ConnectionError::Invalid(ConnectionField::Group));
        }
        tx.execute(
            "UPDATE connection_groups SET name = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![id.to_string(), name],
        )?;
        let group = load_group(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        tx.commit()?;
        Ok(group)
    }

    pub fn move_group(&self, id: Uuid, parent: Option<Uuid>) -> Result<Group, ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let group = load_group(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        let mut ancestor = parent;
        while let Some(at) = ancestor {
            if at == id {
                return Err(ConnectionError::Invalid(ConnectionField::Group));
            }
            ancestor = load_group(&tx, at)?.ok_or(ConnectionError::Invalid(ConnectionField::Group))?.parent;
        }
        if sibling(&tx, parent, &group.name, Some(id))? {
            return Err(ConnectionError::Invalid(ConnectionField::Group));
        }
        tx.execute(
            "UPDATE connection_groups SET parent = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![id.to_string(), parent.map(|parent| parent.to_string())],
        )?;
        let group = load_group(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        tx.commit()?;
        Ok(group)
    }

    pub fn delete_group(&self, id: Uuid) -> Result<(), ConnectionError> {
        let tx = self.active_store()?.conn.unchecked_transaction()?;
        let group = load_group(&tx, id)?.ok_or(ConnectionError::NotFound)?;
        let (id, parent) = (id.to_string(), group.parent.map(|parent| parent.to_string()));
        let clash: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM connection_groups c JOIN connection_groups p
                 ON p.parent IS ?2 AND p.name = c.name AND p.id <> ?1 WHERE c.parent = ?1)",
            params![id, parent],
            |row| row.get(0),
        )?;
        if clash {
            return Err(ConnectionError::Invalid(ConnectionField::Group));
        }
        tx.execute(
            "UPDATE connection_groups SET parent = ?2, updated_at = unixepoch() WHERE parent = ?1",
            params![id, parent],
        )?;
        tx.execute(
            "UPDATE connections SET group_id = ?2, updated_at = unixepoch(), edit_version = edit_version + 1 WHERE group_id = ?1",
            params![id, parent],
        )?;
        tx.execute("DELETE FROM connection_groups WHERE id = ?1", [&id])?;
        tx.commit()?;
        Ok(())
    }
}

const SELECT_GROUP: &str = "SELECT id, parent, name, updated_at FROM connection_groups";

fn group_row(row: &Row) -> rusqlite::Result<Group> {
    Ok(Group {
        id: uuid_at(row, 0)?,
        parent: opt_uuid_at(row, 1)?,
        name: row.get(2)?,
        updated_at: row.get(3)?,
    })
}

fn load_group(conn: &Connection, id: Uuid) -> rusqlite::Result<Option<Group>> {
    conn.query_row(&format!("{SELECT_GROUP} WHERE id = ?1"), [id.to_string()], group_row).optional()
}

fn check_name(name: &str) -> Result<(), ConnectionError> {
    if name.is_empty() || name.contains(char::is_control) {
        return Err(ConnectionError::Invalid(ConnectionField::Group));
    }
    Ok(())
}

fn sibling(conn: &Connection, parent: Option<Uuid>, name: &str, except: Option<Uuid>) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM connection_groups WHERE parent IS ?1 AND name = ?2 AND id IS NOT ?3)",
        params![parent.map(|parent| parent.to_string()), name, except.map(|id| id.to_string())],
        |row| row.get(0),
    )
}

pub(crate) fn find_or_create_group(conn: &Connection, parent: Option<Uuid>, name: &str) -> Result<Uuid, ConnectionError> {
    check_name(name)?;
    let parent = parent.map(|parent| parent.to_string());
    let found = conn
        .query_row(
            "SELECT id FROM connection_groups WHERE parent IS ?1 AND name = ?2 ORDER BY created_at, rowid LIMIT 1",
            params![parent, name],
            |row| uuid_at(row, 0),
        )
        .optional()?;
    if let Some(id) = found {
        return Ok(id);
    }
    let id = random_uuid()?;
    conn.execute(
        "INSERT INTO connection_groups (id, parent, name, created_at, updated_at) VALUES (?1, ?2, ?3, unixepoch(), unixepoch())",
        params![id.to_string(), parent, name],
    )?;
    Ok(id)
}

pub(crate) fn group_exists(conn: &Connection, id: Uuid) -> rusqlite::Result<bool> {
    conn.query_row("SELECT 1 FROM connection_groups WHERE id = ?1", [id.to_string()], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::ConnectionDraft;
    use crate::testing::{draft, vault};

    fn invalid<T: std::fmt::Debug>(result: Result<T, ConnectionError>) {
        assert!(matches!(result, Err(ConnectionError::Invalid(ConnectionField::Group))), "{result:?}");
    }

    #[test]
    fn group_crud() {
        let (_tmp, vault) = vault();
        let top = vault.create_group(None, "Top").unwrap();
        let prod = vault.create_group(Some(top.id), "Prod").unwrap();
        let db = vault.create_group(Some(prod.id), "DB").unwrap();
        assert_eq!((prod.parent, prod.name.as_str()), (Some(top.id), "Prod"));
        assert_eq!((db.parent, db.name.as_str()), (Some(prod.id), "DB"));
        invalid(vault.create_group(Some(prod.id), "DB"));
        invalid(vault.create_group(Some(Uuid::from_u128(9)), "X"));
        invalid(vault.create_group(None, ""));
        invalid(vault.create_group(None, "a\nb"));

        let web = vault.create_group(Some(prod.id), "Web").unwrap();
        let db = vault.rename_group(db.id, "Database").unwrap();
        assert_eq!((db.parent, db.name.as_str()), (Some(prod.id), "Database"));
        invalid(vault.rename_group(web.id, "Database"));
        invalid(vault.rename_group(web.id, ""));
        assert_eq!(vault.rename_group(web.id, "Web").unwrap().name, "Web");
        invalid(vault.move_group(prod.id, Some(db.id)));
        invalid(vault.move_group(prod.id, Some(prod.id)));
        invalid(vault.move_group(db.id, Some(Uuid::from_u128(9))));
        let moved = vault.move_group(db.id, Some(web.id)).unwrap();
        assert_eq!(moved.parent, Some(web.id));
        invalid(vault.move_group(web.id, Some(db.id)));
        let db = vault.move_group(db.id, Some(prod.id)).unwrap();

        let c = vault
            .create_connection(ConnectionDraft {
                group: Some(prod.id),
                ..draft("c", "c.example")
            })
            .unwrap();
        let clash = vault.create_group(Some(top.id), "Web").unwrap();
        let before = (vault.list_groups().unwrap(), vault.get_connection(c.id).unwrap());
        invalid(vault.delete_group(prod.id));
        assert_eq!((vault.list_groups().unwrap(), vault.get_connection(c.id).unwrap()), before);

        vault.delete_group(clash.id).unwrap();
        vault.delete_group(prod.id).unwrap();
        let parents: Vec<_> = vault.list_groups().unwrap().iter().map(|g| (g.id, g.parent)).collect();
        assert_eq!(parents, [(top.id, None), (db.id, Some(top.id)), (web.id, Some(top.id))]);
        assert_eq!(vault.get_connection(c.id).unwrap().unwrap().group, Some(top.id));
        assert!(matches!(vault.delete_group(prod.id), Err(ConnectionError::NotFound)));
        assert!(matches!(vault.rename_group(prod.id, "X"), Err(ConnectionError::NotFound)));
        assert!(matches!(vault.move_group(prod.id, None), Err(ConnectionError::NotFound)));
    }

    #[test]
    fn find_or_create_reuses_exact_name() {
        let (_tmp, vault) = vault();
        let conn = &vault.store.conn;
        let prod = find_or_create_group(conn, None, "Prod").unwrap();
        assert_eq!(find_or_create_group(conn, None, "Prod").unwrap(), prod);
        let lower = find_or_create_group(conn, None, "prod").unwrap();
        assert_ne!(lower, prod);
        let nested = find_or_create_group(conn, Some(prod), "Prod").unwrap();
        assert_ne!(nested, prod);
        assert_eq!(find_or_create_group(conn, Some(prod), "Prod").unwrap(), nested);
        assert_ne!(find_or_create_group(conn, Some(lower), "Prod").unwrap(), nested);
        for bad in ["", "a\nb"] {
            assert!(
                matches!(find_or_create_group(conn, None, bad), Err(ConnectionError::Invalid(ConnectionField::Group))),
                "{bad:?}"
            );
        }

        let groups = vault.list_groups().unwrap();
        let summary: Vec<_> = groups.iter().map(|g| (g.id, g.parent, g.name.as_str())).collect();
        assert_eq!(summary[..3], [(prod, None, "Prod"), (lower, None, "prod"), (nested, Some(prod), "Prod")]);
        assert_eq!(groups.len(), 4);
        assert_eq!(groups[3].parent, Some(lower));
        assert!(groups.iter().all(|g| g.updated_at > 0));
    }
}
