use std::fs;

use jiff::civil::date;

use super::*;
use crate::connections::ConnectionError;
use crate::datadir::DB_FILE;
use crate::store::reencrypt;
use crate::testing::{cost, test_connection, vault};

fn domain() -> CostEntry {
    CostEntry {
        cycle: Cycle::Once,
        due: Some(Due {
            start: date(2027, 1, 31),
            renewed: 3,
        }),
        registry: Some(Registry {
            expires: Some(Expires::At("2027-08-13T04:00:00.5Z".parse().unwrap())),
            registrar: Some("Secret Registrar".to_owned()),
            phase: Phase::AutoRenewed,
            held: Some(Expires::On(date(2026, 8, 13))),
            confirmed: None,
        }),
        ..cost("private.example", &[])
    }
}

fn updated_at(vault: &Vault, id: Uuid) -> i64 {
    vault
        .store
        .conn
        .query_row("SELECT updated_at FROM costs WHERE id = ?1", [id.to_string()], |row| row.get(0))
        .unwrap()
}

#[test]
fn costs_are_sealed_and_listed() {
    let (tmp, mut vault) = vault();
    let entries = [cost("private-server", &[Uuid::from_u128(1), Uuid::from_u128(2)]), domain()];
    let saved = vault.save_costs(&entries.clone().map(|entry| (None, entry))).unwrap();
    assert_eq!(saved.iter().map(|c| &c.entry).collect::<Vec<_>>(), entries.iter().collect::<Vec<_>>());
    assert_eq!(vault.costs().unwrap(), saved);

    let files = [DB_FILE.to_owned(), format!("{DB_FILE}-wal")].map(|name| fs::read(tmp.path().join(name)).unwrap());
    let debug = format!("{saved:?} {:?} {:?}", entries[1].price, entries[1].registry);
    assert!(!debug.contains("1044") && !debug.contains("USD"));
    for private in ["private-server", "private.example", "Example Registrar", "Secret Registrar", "Paid by card"] {
        assert!(!debug.contains(private), "{private}");
        assert!(
            !files.iter().any(|bytes| bytes.windows(private.len()).any(|w| w == private.as_bytes())),
            "{private}"
        );
    }

    vault.delete_cost(saved[0].id).unwrap();
    assert_eq!(vault.costs().unwrap(), saved[1..]);
    vault.clear_key();
    assert!(matches!(vault.costs(), Err(VaultError::Locked)));
    assert!(matches!(vault.save_costs(&[(None, domain())]), Err(VaultError::Locked)));
}

#[test]
fn saving_the_same_writes_nothing() {
    let (_tmp, vault) = vault();
    let id = vault.save_costs(&[(None, domain())]).unwrap()[0].id;
    vault.store.conn.execute("UPDATE costs SET updated_at = 1", []).unwrap();
    let hash = || vault.content_fingerprint(b"{}").unwrap();
    let before = hash();
    assert_eq!(vault.save_costs(&[(Some(id), domain())]).unwrap(), vault.costs().unwrap());
    assert_eq!((hash(), updated_at(&vault, id)), (before, 1));

    let changed = CostEntry {
        notes: "Paid by card.".to_owned(),
        ..domain()
    };
    vault.save_costs(&[(Some(id), changed.clone())]).unwrap();
    assert_eq!(vault.costs().unwrap(), [Cost { id, entry: changed }]);
    assert_ne!(hash(), before);
    assert!(updated_at(&vault, id) > 1);
}

#[test]
fn saving_is_all_or_nothing() {
    let (_tmp, vault) = vault();
    assert!(vault.save_costs(&[(None, domain()), (Some(Uuid::from_u128(9)), domain())]).is_err());
    assert!(vault.costs().unwrap().is_empty());
}

#[test]
fn an_unreadable_cost_fails_the_list_and_is_kept() {
    let (_tmp, vault) = vault();
    vault.save_costs(&[(None, domain()), (None, domain())]).unwrap();
    let conn = &vault.store.conn;
    conn.execute("UPDATE costs SET entry = (SELECT entry FROM costs WHERE rowid = 2) WHERE rowid = 1", [])
        .unwrap();
    assert!(matches!(vault.costs(), Err(VaultError::Crypto(EnvelopeError::Auth))));
    let tx = conn.unchecked_transaction().unwrap();
    assert!(reencrypt(&tx, vault.vault_id(), vault.key().unwrap(), &[42; 32]).is_err());
    assert_eq!(tx.query_row("SELECT count(*) FROM costs", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
}

#[test]
fn deleting_a_host_leaves_its_costs() {
    let (_tmp, mut vault) = vault();
    let [a, b, c, d] = [1, 2, 3, 4].map(|port| test_connection(&vault, port));
    vault.delete_connection(d).unwrap();
    let saved = vault
        .save_costs(&[(None, cost("both", &[a, b])), (None, cost("one", &[a])), (None, cost("other", &[b]))])
        .unwrap();
    vault.store.conn.execute("UPDATE costs SET updated_at = 1", []).unwrap();
    vault.delete_connection(a).unwrap();
    let left = vault.costs().unwrap();
    assert_eq!(
        left.iter().map(|c| (c.id, c.entry.name.as_str(), c.entry.hosts.as_slice())).collect::<Vec<_>>(),
        [(saved[0].id, "both", [b].as_slice()), (saved[1].id, "one", &[]), (saved[2].id, "other", &[b])]
    );
    assert_eq!(updated_at(&vault, saved[2].id), 1);

    vault.clear_key();
    assert!(matches!(vault.delete_connection(b), Err(ConnectionError::Vault(VaultError::Locked))));
    assert!(vault.get_connection(b).unwrap().is_some());
    for cost in saved {
        vault.delete_cost(cost.id).unwrap();
    }
    vault.delete_connection(c).unwrap();
    assert!(matches!(vault.delete_connection(c), Err(ConnectionError::NotFound)));
}
