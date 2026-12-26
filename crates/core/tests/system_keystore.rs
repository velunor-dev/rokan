//! Touches the real macOS keychain, so it is `#[ignore]` and run by hand:
//! `cargo test -p rokan-core --test system_keystore -- --ignored`.
//! Each test only uses a fresh item under service `Rokan.test` with a random UUID user, and deletes
//! that item whatever the outcome; no existing item is read or written. A failed cleanup prints the
//! service and user so the leftover item can be removed by hand, and fails the test unless the
//! body already failed, in which case the body's failure is kept.
#![cfg(target_os = "macos")]

use std::panic::{self, AssertUnwindSafe};

use rokan_core::keystore::{KeyStore, KeyStoreError, SystemKeyStore};

const SERVICE: &str = "Rokan.test";

fn with_fresh_item(body: impl FnOnce(&SystemKeyStore)) {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).unwrap();
    let user = uuid::Builder::from_random_bytes(bytes).into_uuid().to_string();
    let store = SystemKeyStore::new(SERVICE, &user).unwrap();

    let body = panic::catch_unwind(AssertUnwindSafe(|| body(&store)));
    let cleanup = store.delete();
    if cleanup.is_err() {
        eprintln!("cleanup failed: keychain item service={SERVICE} user={user} may remain");
    }
    if let Err(payload) = body {
        panic::resume_unwind(payload);
    }
    assert!(cleanup.is_ok(), "cleanup failed for service={SERVICE} user={user}");
}

#[test]
#[ignore = "writes to the real keychain"]
fn create_load_delete_round_trip() {
    with_fresh_item(|store| {
        assert_eq!(store.load(), Ok(None));
        store.create(b"rokan test item").unwrap();
        assert_eq!(store.load(), Ok(Some(b"rokan test item".to_vec())));
        assert_eq!(store.create(b"other"), Err(KeyStoreError::Exists));
        assert_eq!(store.load(), Ok(Some(b"rokan test item".to_vec())));
        store.delete().unwrap();
        assert_eq!(store.load(), Ok(None));
        store.delete().unwrap();
    });
}

#[test]
#[ignore = "writes to the real keychain"]
fn replace_round_trip() {
    with_fresh_item(|store| {
        assert_eq!(store.replace(b"rokan test item", b"new"), Err(KeyStoreError::Changed));
        assert_eq!(store.load(), Ok(None));
        store.create(b"rokan test item").unwrap();
        assert_eq!(store.replace(b"other", b"new"), Err(KeyStoreError::Changed));
        assert_eq!(store.load(), Ok(Some(b"rokan test item".to_vec())));
        store.replace(b"rokan test item", b"rokan replaced item").unwrap();
        assert_eq!(store.load(), Ok(Some(b"rokan replaced item".to_vec())));
    });
}
