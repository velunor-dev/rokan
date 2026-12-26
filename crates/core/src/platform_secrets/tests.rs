use super::*;
use crate::access::{DesktopTier, Scope, Tier};
use crate::testing::vault;
use crate::vault::kdf::RootKey;
use crate::vault::keychain::Unlock;

fn draft(name: &str, vars: &[(&str, &str)]) -> SecretDraft {
    SecretDraft {
        name: name.into(),
        platform: Platform::Cloudflare,
        note: "test".into(),
        vars: vars.iter().map(|&(k, v)| (k.into(), Zeroizing::new(v.into()))).collect(),
    }
}

fn key(v: &Vault) -> Uuid {
    v.create_access_key("read", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), None)
        .unwrap()
        .0
        .id
}

#[test]
fn create_validates_name_vars_and_sizes() {
    let (_tmp, v) = vault();
    let reject = |d: SecretDraft| assert!(matches!(v.create_platform_secret(&d), Err(VaultError::Store(StoreError::Malformed))));
    for name in ["", "-a", "A", "a_b", "a b", "中", &"a".repeat(64)] {
        reject(draft(name, &[("A", "ok")]));
    }
    for field in ["", "1A", "a", "A-B", "A=", "中"] {
        reject(draft("bad", &[(field, "ok")]));
    }
    reject(draft("dup", &[("A", "1"), ("A", "2")]));
    reject(draft("nul", &[("A", "a\0b")]));
    reject(draft("long", &[("A", &"x".repeat(16 * 1024 + 1))]));
    let mut d = draft(&format!("0-{}", "a".repeat(61)), &[("_", &"x".repeat(16 * 1024))]);
    d.vars.extend((1..32).map(|i| (format!("_A{i}"), Zeroizing::new(String::new()))));
    let saved = v.create_platform_secret(&d).unwrap();
    assert_eq!(saved.vars.len(), 32);
    reject(draft(&d.name, &[("B", "ok")]));
    d.name = "many".into();
    d.vars.push(("Z".into(), Zeroizing::new(String::new())));
    reject(d);
    assert_eq!(v.list_platform_secrets().unwrap(), [saved]);
}

#[test]
fn values_are_encrypted_and_readable_after_root_change() {
    let (_tmp, mut v) = vault();
    let marker = "platform-value-for-encryption-test";
    let d = draft("test", &[("TOKEN", marker)]);
    let id = v.create_platform_secret(&d).unwrap().id;
    let blob = |v: &Vault| v.store.get_secret("platform-secret", &id.to_string(), "TOKEN").unwrap().unwrap();
    let before = blob(&v);
    assert!(!before.windows(marker.len()).any(|w| w == marker.as_bytes()));
    let chain = v.keychain();
    let unlocked = chain.unlock(Unlock::Stored).unwrap();
    let root = RootKey::generate().unwrap();
    let prepared = chain.prepare_root(&unlocked, &root, None).unwrap();
    v.change_root(&root, &prepared).unwrap();
    assert!(blob(&v) != before);
    assert!(v.platform_secret_values(id).unwrap() == d.vars);
}

#[test]
fn update_replaces_values_atomically() {
    let (_tmp, v) = vault();
    let original = draft("first", &[("A", "one"), ("B", "two")]);
    let saved = v.create_platform_secret(&original).unwrap();
    let id = saved.id;
    let mut next = draft("second", &[("B", "changed"), ("C", "three")]);
    next.platform = Platform::Aws;
    next.note = "edited".into();
    v.store
        .conn
        .execute_batch("CREATE TRIGGER fail BEFORE INSERT ON secrets WHEN NEW.field='C' BEGIN SELECT RAISE(ABORT,'fail'); END;")
        .unwrap();
    assert!(v.update_platform_secret(id, &next).is_err());
    assert_eq!(v.list_platform_secrets().unwrap(), std::slice::from_ref(&saved));
    assert!(v.platform_secret_values(id).unwrap() == original.vars);
    v.store.conn.execute_batch("DROP TRIGGER fail").unwrap();
    v.touch_platform_secret(id, 42).unwrap();
    v.update_platform_secret(id, &next).unwrap();
    let updated = &v.list_platform_secrets().unwrap()[0];
    assert_eq!((updated.id, updated.created_at, updated.last_used_at), (id, saved.created_at, Some(42)));
    assert_eq!((&updated.name, updated.platform, &updated.note), (&next.name, next.platform, &next.note));
    assert_eq!(updated.vars, ["B", "C"]);
    assert!(v.platform_secret_values(id).unwrap() == next.vars);
    assert!(v.store.get_secret("platform-secret", &id.to_string(), "A").unwrap().is_none());
    assert!(v.update_platform_secret(Uuid::nil(), &next).is_err());
}

#[test]
fn failed_grant_write_rolls_back_access_key_and_grants() {
    let (_tmp, v) = vault();
    let old = v.create_platform_secret(&draft("old", &[])).unwrap().id;
    let new = v.create_platform_secret(&draft("new", &[])).unwrap().id;
    let id = key(&v);
    v.set_key_secrets(id, &[old]).unwrap();
    let before = v.list_access_keys().unwrap();
    v.store
        .conn
        .execute_batch("CREATE TRIGGER fail_grant BEFORE INSERT ON access_key_secrets BEGIN SELECT RAISE(ABORT,'fail'); END;")
        .unwrap();
    assert!(
        v.update_access_key_with_secrets(id, "changed", Tier::Full, DesktopTier::None, Scope::Connections(vec![]), Some(123), &[new])
            .is_err()
    );
    assert_eq!(v.list_access_keys().unwrap(), before);
    assert_eq!(v.key_secrets(id).unwrap(), [old]);
    assert!(
        v.create_access_key_with_secrets("another", Tier::Full, DesktopTier::None, Scope::Groups(vec![]), None, &[new])
            .is_err()
    );
    assert_eq!(v.list_access_keys().unwrap(), before);
}

#[test]
fn grant_updates_and_deletion_are_atomic_and_locked_metadata_remains_visible() {
    let (_tmp, mut v) = vault();
    let id = v.create_platform_secret(&draft("test", &[("A", "a"), ("B", "b")])).unwrap().id;
    let k = key(&v);
    assert!(v.key_secrets(k).unwrap().is_empty());
    v.set_key_secrets(k, &[id]).unwrap();
    assert!(v.set_key_secrets(k, &[id, Uuid::nil()]).is_err());
    assert_eq!(v.key_secrets(k).unwrap(), [id]);
    v.delete_platform_secret(id).unwrap();
    assert!(v.list_platform_secrets().unwrap().is_empty());
    assert!(v.key_secrets(k).unwrap().is_empty());
    assert_eq!(
        v.store
            .conn
            .query_row("SELECT count(*) FROM secrets WHERE record_type='platform-secret'", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let s = v.create_platform_secret(&draft("test", &[("Z", ""), ("A", "a")])).unwrap();

    v.set_key_secrets(k, &[s.id]).unwrap();
    v.clear_key();
    assert_eq!(s.vars, ["Z", "A"]);
    assert_eq!(v.key_secrets(k).unwrap(), [s.id]);
    assert_eq!(v.keys_using_secret(s.id).unwrap(), [k]);
    assert_eq!(v.list_platform_secrets().unwrap(), [s]);
}

#[test]
fn values_need_unlock() {
    let (_tmp, mut v) = vault();
    let d = draft("test", &[("Z", ""), ("A", "value")]);
    let id = v.create_platform_secret(&d).unwrap().id;
    assert!(v.platform_secret_values(id).unwrap() == d.vars);
    v.delete_secret("platform-secret", &id.to_string(), "A").unwrap();
    assert!(v.platform_secret_values(id).is_err());
    v.clear_key();
    for id in [id, Uuid::nil()] {
        assert!(matches!(v.platform_secret_values(id), Err(VaultError::Locked)));
    }
}

#[test]
fn no_value_in_errors_or_debug() {
    let (_tmp, mut v) = vault();
    let marker = "private-marker-for-debug-test";
    let mut d = draft("test", &[("TOKEN", marker)]);
    assert!(!format!("{d:?}").contains(marker));
    let id = v.create_platform_secret(&d).unwrap().id;
    let duplicate = v.create_platform_secret(&d).unwrap_err();
    d.vars[0].1.push('\0');
    let invalid = v.update_platform_secret(id, &d).unwrap_err();
    v.delete_secret("platform-secret", &id.to_string(), "TOKEN").unwrap();
    let missing = v.platform_secret_values(id).unwrap_err();
    v.clear_key();
    let locked = v.platform_secret_values(id).unwrap_err();
    for error in [duplicate, invalid, missing, locked] {
        assert!(!error.to_string().contains(marker));
        assert!(!format!("{error:?}").contains(marker));
    }
}
