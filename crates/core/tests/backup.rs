//! Exercise compressed version 1 restore with a fresh vault and ephemeral credentials.

use std::{path::Path, sync::Arc};

use rokan_core::{
    access::{DesktopTier, Scope, Tier},
    connections::{AuthRef, ConnectionDraft, SecretChange},
    datadir::DataDir,
    keystore::{KeyStore, MemoryKeyStore},
    vault::{
        kdf::RootKey,
        open::{OpenOutcome, Vault},
        recovery,
        restore::{self, Counts},
        slots::SlotList,
    },
};
use uuid::Uuid;
use zeroize::Zeroizing;

fn open(dir: &Path, main: &Arc<MemoryKeyStore>) -> Vault {
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(dir).unwrap(), main.clone()).unwrap() else {
        panic!("missing test root")
    };
    vault
}

#[test]
fn v1_backup_restores() {
    let (file, root) = export();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let main = Arc::new(MemoryKeyStore::new());
    let item = MemoryKeyStore::new();
    let current = open(path, &main).current().unwrap();
    let checked = restore::check(path, &file, root, current).unwrap();
    assert_eq!(
        checked.counts(),
        Counts {
            hosts: 1,
            keys: 1,
            secrets: 1,
            commands: 1,
            costs: 0
        }
    );
    assert!(checked.current_counts().is_none());
    restore::stage(path, &item, checked, br#"{"format":1}"#, None).unwrap();
    assert!(path.join(restore::STAGE_DIR).is_dir());
    restore::finish(path, &*main, &item).unwrap();
    let vault = open(path, &main);
    let hosts = vault.list_connections().unwrap();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].host, "fixture.example");
    assert!(vault.has_connection_password(hosts[0].id).unwrap());
    assert_eq!(vault.list_keys().unwrap().len(), 1);
    assert_eq!(vault.list_commands().unwrap()[0].line, "echo fixture");
    let keys = vault.list_access_keys().unwrap();
    assert_eq!(keys.len(), 1);
    assert!(keys[0].paused);
}

fn export() -> (Vec<u8>, RootKey) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let root = RootKey::generate().unwrap();
    let words = recovery::words(&root);
    let main = Arc::new(MemoryKeyStore::new());
    main.create(&SlotList::new_direct(Uuid::from_u128(42), root).encode().unwrap()).unwrap();
    let vault = open(path, &main);
    let key = vault.generate_ed25519("Fixture SSH").unwrap();
    let profile = vault
        .save_connection(
            None,
            ConnectionDraft {
                name: "Fixture".into(),
                host: "fixture.example".into(),
                port: 22,
                user: "fixture".into(),
                auth: vec![AuthRef::Key(key.id), AuthRef::Password],
                jump: vec![],
                proxy: None,
                known_hosts: None,
                group: None,
                notes: String::new(),
                incomplete: vec![],
                tags: vec![],
                favorite: false,
                options: Default::default(),
            },
            None,
            SecretChange::Set(Zeroizing::new("synthetic-password".into())),
            SecretChange::Keep,
        )
        .unwrap();
    vault.record_command("echo fixture").unwrap();
    vault
        .create_access_key("Fixture access", Tier::ReadOnly, DesktopTier::None, Scope::Connections(vec![profile.id]), None)
        .unwrap();
    let file = vault.export_backup(b"{}").unwrap();
    (file, recovery::parse(words.as_str()).unwrap())
}
