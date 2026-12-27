use std::path::PathBuf;
use std::sync::Arc;

use rokan_import::Incomplete;
use rokan_ssh::Endpoint;
use rokan_ssh::transport::ProxyKind;
use rusqlite::Connection;
use ssh_key::PrivateKey;
use ssh_key::private::{Ed25519Keypair, KeypairData};
use uuid::Uuid;

use super::*;
use crate::datadir::{DB_FILE, DataDir};
use crate::keystore::{KeyStore, MemoryKeyStore};
use crate::testing::{draft, vault};
use crate::vault::open::{OpenOutcome, Vault};

const SECRET: &str = "hunter2-secret";

fn changed(result: Result<(), ConnectionError>) -> bool {
    matches!(result, Err(ConnectionError::DeploymentChanged))
}

fn deployment(id: u128, connection: Uuid, key: Uuid) -> Deployment {
    Deployment {
        id: Uuid::from_u128(id),
        connection,
        key,
        fingerprint: "SHA256:abc".to_owned(),
        target: Endpoint {
            host: "host.example".to_owned(),
            port: 22,
        },
        user: "root".to_owned(),
        revision: 1,
        write: WriteStatus::Pending,
        verify: VerifyStatus::NotRun,
        updated_at: 100,
        line: None,
        revoke: None,
    }
}

fn host_key(seed: u8) -> ssh_key::PublicKey {
    PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(&[seed; 32])), "")
        .unwrap()
        .public_key()
        .clone()
}

#[test]
fn create_then_get_roundtrip() {
    let (_tmp, vault) = vault();
    let bastion = vault.create_connection(draft("bastion", "bastion.example")).unwrap();
    let key = vault.generate_ed25519("k").unwrap().id;
    let mut expected = ConnectionDraft {
        port: 2222,
        user: "deploy".to_owned(),
        auth: vec![AuthRef::Key(key), AuthRef::Agent, AuthRef::KeyboardInteractive, AuthRef::Password],
        jump: vec![bastion.id],
        proxy: Some(ProxyConfig {
            kind: ProxyKind::Http,
            host: "Proxy.Example".to_owned(),
            port: 3128,
            user: Some("proxy-user".to_owned()),
        }),
        known_hosts: Some(vec![PathBuf::from("/etc/ssh/ssh_known_hosts"), PathBuf::from("/tmp/kh")]),
        ..draft("Web", "Host.Example")
    };
    let created = vault.create_connection(expected.clone()).unwrap();
    expected.host = "host.example".into();
    expected.proxy.as_mut().unwrap().host = "proxy.example".into();
    assert_eq!(draft_of(created.clone()), expected);
    assert_eq!((created.revision, created.edit_version, created.last_used_at), (1, 1, None));
    assert_eq!(vault.get_connection(created.id).unwrap(), Some(created.clone()));
    assert_eq!(vault.list_connections().unwrap(), vec![bastion, created]);
    assert_eq!(vault.get_connection(Uuid::from_u128(1)).unwrap(), None);
}

#[test]
fn routing_changes_alone_bump_the_revision() {
    let (_tmp, vault) = vault();
    let mut d = draft("a", "a.example");
    d.auth = vec![AuthRef::Password, AuthRef::Agent];
    let c = vault.create_connection(d.clone()).unwrap();
    assert_eq!(c.revision, 1);
    d.name = "renamed".to_owned();
    let c = vault.update_connection(c.id, d.clone()).unwrap();
    assert_eq!((c.revision, c.name.as_str()), (1, "renamed"));
    assert_eq!(vault.update_connection(c.id, d.clone()).unwrap().revision, 1);
    d.port = 2200;
    assert_eq!(vault.update_connection(c.id, d.clone()).unwrap().revision, 2);
    d.auth = vec![AuthRef::Agent, AuthRef::Password];
    assert_eq!(vault.update_connection(c.id, d.clone()).unwrap().revision, 3);
    vault.set_connection_password(c.id, Some("pw")).unwrap();
    vault.set_proxy_password(c.id, Some("pw")).unwrap();
    assert_eq!(vault.get_connection(c.id).unwrap().unwrap().revision, 3);
    assert!(matches!(vault.update_connection(Uuid::from_u128(1), d.clone()), Err(ConnectionError::NotFound)));
    let mut c = get(&vault, c.id);
    let prod = group(&vault, "Prod");
    type Change<'a> = &'a dyn Fn(&mut ConnectionDraft);
    let steps: [(&str, bool, Change); 12] = [
        ("group", false, &|d: &mut ConnectionDraft| d.group = Some(prod)),
        ("notes", false, &|d: &mut ConnectionDraft| d.notes = "note".to_owned()),
        ("incomplete", true, &|d: &mut ConnectionDraft| d.incomplete = vec![unsupported("BatchMode")]),
        ("other incomplete", false, &|d: &mut ConnectionDraft| {
            d.incomplete = vec![unsupported("CheckHostIP")]
        }),
        ("complete", true, &|d: &mut ConnectionDraft| d.incomplete.clear()),
        ("keepalive", true, &|d: &mut ConnectionDraft| d.options.keepalive = 0),
        ("forward_agent", true, &|d: &mut ConnectionDraft| d.options.forward_agent = true),
        ("startup", false, &|d: &mut ConnectionDraft| d.options.startup = "ls -la".to_owned()),
        ("encoding", false, &|d: &mut ConnectionDraft| d.options.encoding = "Big5".to_owned()),
        ("shell_integration", false, &|d: &mut ConnectionDraft| d.options.shell_integration = true),
        ("keep", false, &|d: &mut ConnectionDraft| d.options.keep = true),
        ("plain", false, &|d: &mut ConnectionDraft| d.options.keep = false),
    ];
    for (field, bumps, change) in steps {
        change(&mut d);
        let updated = vault.update_connection(c.id, d.clone()).unwrap();
        let expected = (c.revision + u64::from(bumps), c.edit_version + 1);
        assert_eq!((updated.revision, updated.edit_version), expected, "{field}");
        assert_eq!(get(&vault, c.id).options, d.options, "{field}");
        c = updated;
    }
    assert_eq!((c.group, c.notes.as_str()), (d.group, "note"));
}

fn connection(vault: &Vault) -> ConnectionProfile {
    vault.create_connection(draft("c", "c.example")).unwrap()
}

fn group(vault: &Vault, name: &str) -> Uuid {
    crate::groups::find_or_create_group(&vault.store.conn, None, name).unwrap()
}

fn unsupported(option: &str) -> Incomplete {
    Incomplete::UnsupportedOption {
        option: option.to_owned(),
        file: "/home/u/.ssh/config".to_owned(),
        line: 3,
    }
}

#[test]
fn incomplete_profiles_and_agent_paths_round_trip_with_validation() {
    let (_tmp, vault) = vault();
    let prod = group(&vault, "Prod");
    let mut d = draft("half", "half.example");
    d.user = String::new();
    d.auth = vec![];
    d.notes = "imported from ssh_config".to_owned();
    d.group = Some(prod);
    d.incomplete = vec![Incomplete::MissingUser, unsupported("BatchMode")];
    let created = vault.create_connection(d.clone()).unwrap();
    assert_eq!(
        (&created.user, &created.auth, &created.notes, created.group, &created.incomplete),
        (&d.user, &d.auth, &d.notes, d.group, &d.incomplete)
    );
    assert_eq!(vault.get_connection(created.id).unwrap(), Some(created.clone()));
    assert_eq!(vault.list_connections().unwrap(), vec![created]);

    let mut control = d.clone();
    control.user = "ro\not".to_owned();
    assert!(matches!(vault.create_connection(control), Err(ConnectionError::Invalid(ConnectionField::User))));
    let mut missing = d.clone();
    missing.group = Some(Uuid::from_u128(77));
    assert!(matches!(vault.create_connection(missing), Err(ConnectionError::NotFound)));
    let mut complete = d.clone();
    complete.incomplete.clear();
    assert!(matches!(
        vault.create_connection(complete.clone()),
        Err(ConnectionError::Invalid(ConnectionField::User))
    ));
    complete.user = "root".to_owned();
    assert!(matches!(
        vault.create_connection(complete),
        Err(ConnectionError::Invalid(ConnectionField::Auth))
    ));

    let mut d = draft("a", "a.example");
    d.auth = vec![AuthRef::AgentPath(PathBuf::from("/tmp/a.sock")), AuthRef::Agent];
    let c = vault.create_connection(d.clone()).unwrap();
    assert_eq!(vault.get_connection(c.id).unwrap().unwrap().auth, d.auth);
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        d.auth = vec![AuthRef::AgentPath(PathBuf::from(OsStr::from_bytes(b"/tmp/\xff.sock")))];
        assert!(matches!(vault.update_connection(c.id, d), Err(ConnectionError::Invalid(ConnectionField::Auth))));
    }
}

#[test]
fn validate_hosts_ports_auth_and_proxy_users() {
    let (_tmp, vault) = vault();
    let long = "a".repeat(254);
    for bad in ["a b", "a\r\nb", "x/y", "", long.as_str()] {
        let result = vault.create_connection(draft("h", bad));
        assert!(matches!(result, Err(ConnectionError::Invalid(_))), "{bad:?}: {result:?}");
        let mut d = draft("h", "ok.example");
        d.proxy = Some(ProxyConfig {
            kind: ProxyKind::Socks5,
            host: bad.to_owned(),
            port: 1080,
            user: None,
        });
        assert!(matches!(vault.create_connection(d), Err(ConnectionError::Invalid(_))), "proxy {bad:?}");
    }
    let mut d = draft("h", "ok.example");
    d.port = 0;
    assert!(matches!(vault.create_connection(d), Err(ConnectionError::Invalid(_))));
    for user in ["", "ro\not"] {
        let mut d = draft("h", "ok.example");
        d.user = user.to_owned();
        assert!(matches!(vault.create_connection(d), Err(ConnectionError::Invalid(_))), "{user:?}");
    }
    let mut d = draft("h", "ok.example");
    d.auth.clear();
    assert!(matches!(vault.create_connection(d), Err(ConnectionError::Invalid(_))));
    assert!(vault.list_connections().unwrap().is_empty());
    assert_eq!(vault.create_connection(draft("h", "::1")).unwrap().host, "::1");
    assert_eq!(vault.create_connection(draft("h", "Host.Example")).unwrap().host, "host.example");

    let save = |kind, user: Option<&str>| {
        let mut d = draft("h", "ok.example");
        d.proxy = Some(ProxyConfig {
            kind,
            host: "proxy.example".into(),
            port: 1080,
            user: user.map(str::to_owned),
        });
        vault.create_connection(d)
    };
    let limit = "用".repeat(85);
    let over = format!("{limit}a");
    for (kind, user) in [(ProxyKind::Socks5, "a\nb"), (ProxyKind::Http, "a\nb"), (ProxyKind::Socks5, over.as_str())] {
        assert!(
            matches!(save(kind, Some(user)), Err(ConnectionError::Invalid(ConnectionField::ProxyUser))),
            "{kind:?} {user:?}"
        );
    }
    for user in [Some("用户"), Some(limit.as_str()), Some(""), None] {
        assert_eq!(save(ProxyKind::Socks5, user).unwrap().proxy.unwrap().user.as_deref(), user);
    }
    let long = "a".repeat(300);
    assert_eq!(save(ProxyKind::Http, Some(&long)).unwrap().proxy.unwrap().user, Some(long));
}

#[test]
fn jump_validation() {
    let (_tmp, vault) = vault();
    let a = vault.create_connection(draft("a", "a.example")).unwrap();
    let b = vault.create_connection(draft("b", "b.example")).unwrap();
    let c = connection(&vault);
    let with_jump = |name: &str, jump: Vec<Uuid>| ConnectionDraft {
        jump,
        ..draft(name, &format!("{name}.example"))
    };

    assert!(matches!(
        vault.update_connection(a.id, with_jump("a", vec![a.id])),
        Err(ConnectionError::JumpCycle)
    ));
    assert!(matches!(
        vault.update_connection(a.id, with_jump("a", vec![b.id, b.id])),
        Err(ConnectionError::Invalid(_))
    ));
    assert!(matches!(
        vault.update_connection(a.id, with_jump("a", vec![Uuid::from_u128(77)])),
        Err(ConnectionError::NotFound)
    ));
    assert!(matches!(
        vault.create_connection(with_jump("d", vec![Uuid::from_u128(77)])),
        Err(ConnectionError::NotFound)
    ));
    vault.update_connection(a.id, with_jump("a", vec![b.id])).unwrap();
    assert!(matches!(
        vault.update_connection(b.id, with_jump("b", vec![c.id])),
        Err(ConnectionError::NestedJump)
    ));
    let mut proxied = draft("b", "b.example");
    proxied.proxy = Some(ProxyConfig {
        kind: ProxyKind::Socks5,
        host: "proxy.example".to_owned(),
        port: 1080,
        user: None,
    });
    assert!(matches!(vault.update_connection(b.id, proxied), Err(ConnectionError::NestedJump)));
    assert!(matches!(
        vault.update_connection(c.id, with_jump("c", vec![a.id])),
        Err(ConnectionError::NestedJump)
    ));
    assert!(matches!(vault.create_connection(with_jump("d", vec![a.id])), Err(ConnectionError::NestedJump)));
    assert_eq!(vault.get_connection(b.id).unwrap(), Some(b.clone()));

    match vault.delete_connection(b.id) {
        Err(ConnectionError::InUse { by }) => assert_eq!(by, vec![a.id]),
        other => panic!("expected InUse, got {other:?}"),
    }
    assert!(vault.get_connection(b.id).unwrap().is_some());
    vault.delete_connection(a.id).unwrap();
    vault.delete_connection(b.id).unwrap();
    assert!(matches!(vault.delete_connection(b.id), Err(ConnectionError::NotFound)));
}

#[test]
fn delete_removes_secrets_atomically() {
    let (tmp, vault) = vault();
    let key = Uuid::from_u128(5);
    let target = vault.create_connection(draft("t", "t.example")).unwrap();
    let other = vault.create_connection(draft("o", "o.example")).unwrap();
    for (n, c) in [(1, &target), (2, &other)] {
        vault.set_connection_password(c.id, Some("pw1")).unwrap();
        vault.set_proxy_password(c.id, Some("pw2")).unwrap();
        vault.record_deployment(&deployment(n, c.id, key), None).unwrap();
        vault.record_recent_paths(c.id, &[(true, "/srv".into())]).unwrap();
    }
    let referrer = vault
        .create_connection(ConnectionDraft {
            jump: vec![target.id],
            ..draft("r", "r.example")
        })
        .unwrap();

    assert!(matches!(vault.delete_connection(target.id), Err(ConnectionError::InUse { .. })));
    assert_eq!(passwords(&vault, target.id), pair(Some("pw1"), Some("pw2")));
    assert_eq!(vault.deployments_for_connection(target.id).unwrap().len(), 1);

    vault.delete_connection(referrer.id).unwrap();
    vault.delete_connection(target.id).unwrap();
    assert_eq!(vault.get_connection(target.id).unwrap(), None);
    assert_eq!(passwords(&vault, target.id), pair(None, None));
    assert!(vault.deployments_for_connection(target.id).unwrap().is_empty());
    let rows: i64 = Connection::open(tmp.path().join(DB_FILE))
        .unwrap()
        .query_row("SELECT count(*) FROM secrets WHERE record_id = ?1", [target.id.to_string()], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0);

    assert_eq!(passwords(&vault, other.id), pair(Some("pw1"), Some("pw2")));
    assert_eq!(vault.deployments_for_key(key).unwrap(), vec![deployment(2, other.id, key)]);
    let recent: Vec<Uuid> = vault.list_recent_paths().unwrap().into_iter().map(|recent| recent.connection).collect();
    assert_eq!(recent, [other.id]);
}

#[test]
fn passwords_set_and_clear() {
    let (_tmp, mut vault) = vault();
    let c = connection(&vault);
    assert!(vault.connection_password(c.id).unwrap().is_none());
    assert!(!vault.has_connection_password(c.id).unwrap());
    vault.set_connection_password(c.id, Some("one")).unwrap();
    vault.set_connection_password(c.id, Some("two")).unwrap();
    assert_eq!(vault.connection_password(c.id).unwrap().as_deref().map(String::as_str), Some("two"));
    assert!(vault.has_connection_password(c.id).unwrap());
    assert!(vault.proxy_password(c.id).unwrap().is_none());
    assert!(!vault.has_proxy_password(c.id).unwrap());
    vault.set_proxy_password(c.id, Some("three")).unwrap();
    assert!(vault.has_proxy_password(c.id).unwrap());
    vault.set_connection_password(c.id, None).unwrap();
    assert!(vault.connection_password(c.id).unwrap().is_none());
    assert!(!vault.has_connection_password(c.id).unwrap());
    let missing = Uuid::from_u128(1);
    assert!(matches!(vault.set_connection_password(missing, Some("x")), Err(ConnectionError::NotFound)));
    assert!(matches!(vault.set_proxy_password(missing, Some("x")), Err(ConnectionError::NotFound)));
    vault.clear_key();
    for has in [Vault::has_connection_password, Vault::has_proxy_password] {
        assert!(matches!(has(&vault, c.id), Err(ConnectionError::Vault(VaultError::Locked))));
        assert!(matches!(has(&vault, missing), Err(ConnectionError::Vault(VaultError::Locked))));
    }
}

#[test]
fn deployment_upsert_and_queries() {
    let (_tmp, vault) = vault();
    let c = connection(&vault);
    let (k1, k2) = (Uuid::from_u128(5), Uuid::from_u128(6));
    let mut first = deployment(1, c.id, k1);
    vault.record_deployment(&first, None).unwrap();
    first.write = WriteStatus::AlreadyPresentRestricted;
    first.verify = VerifyStatus::VerifiedSecondFactor;
    first.updated_at = 200;
    vault.record_deployment(&first, Some((WriteStatus::Pending, VerifyStatus::NotRun))).unwrap();
    let second = Deployment {
        write: WriteStatus::Written,
        verify: VerifyStatus::Pending,
        ..deployment(2, c.id, k2)
    };
    vault.record_deployment(&second, None).unwrap();
    assert_eq!(vault.deployments_for_connection(c.id).unwrap(), vec![second.clone(), first.clone()]);
    assert_eq!(vault.deployments_for_key(k1).unwrap(), vec![first]);
    assert_eq!(vault.deployments_for_key(k2).unwrap(), vec![second]);
    assert!(matches!(
        vault.record_deployment(&deployment(3, Uuid::from_u128(1), k1), None),
        Err(ConnectionError::NotFound)
    ));
}

#[test]
fn deployment_writes_are_conditional() {
    let (_tmp, vault) = vault();
    let c = connection(&vault);
    let route = [(c.id, c.revision)];
    let pending = deployment(1, c.id, vault.generate_ed25519("k").unwrap().id);
    vault.record_deployment(&pending, None).unwrap();

    assert!(changed(vault.record_deployment(&pending, None)));
    let verified = Deployment {
        write: WriteStatus::Written,
        verify: VerifyStatus::Verified,
        ..pending.clone()
    };
    let was = Some((WriteStatus::Pending, VerifyStatus::NotRun));
    assert!(vault.record_verification(&verified, was, &route).unwrap());
    let failed = Deployment {
        write: WriteStatus::Failed,
        ..pending.clone()
    };
    assert!(changed(vault.record_deployment(&failed, was)));
    assert!(matches!(
        vault.record_verification(&failed, was, &[(c.id, c.revision + 1)]),
        Err(ConnectionError::DeploymentChanged)
    ));
    assert_eq!(vault.deployments_for_connection(c.id).unwrap(), std::slice::from_ref(&verified));
    vault.record_deployment(&failed, Some((verified.write, verified.verify))).unwrap();
    assert_eq!(vault.deployments_for_connection(c.id).unwrap(), [failed]);
}

#[test]
fn revoke_writes_are_conditional_and_mark_the_same_line() {
    let (_tmp, vault) = vault();
    let (c, d) = (
        vault.create_connection(draft("c", "c.example")).unwrap(),
        vault.create_connection(draft("d", "c.example")).unwrap(),
    );
    let key = Uuid::from_u128(5);
    let record = |n: u128, connection: Uuid, line: &str| {
        let d = Deployment {
            write: WriteStatus::Written,
            line: Some(line.to_owned()),
            ..deployment(n, connection, key)
        };
        vault.record_deployment(&d, None).unwrap();
        d
    };
    let (first, same, other, elsewhere) = (record(1, c.id, "l"), record(2, c.id, "l"), record(3, c.id, "m"), record(4, d.id, "l"));
    let sent = Deployment {
        revoke: Some(RevokeStatus::Sent),
        ..first.clone()
    };

    assert!(changed(vault.record_revoke(&sent, Some(RevokeStatus::Sent), "l")));
    vault.record_revoke(&sent, None, "l").unwrap();
    assert!(changed(vault.record_revoke(&sent, None, "l")));
    assert!(changed(vault.record_deployment(&first, Some((first.write, first.verify)))));
    let done = Deployment {
        revoke: Some(RevokeStatus::Revoked {
            found: Found::Line,
            manual: false,
            server: ServerCheck::Unchecked,
        }),
        updated_at: 300,
        ..first.clone()
    };
    assert!(changed(vault.record_revoke(
        &Deployment { line: None, ..done.clone() },
        Some(RevokeStatus::Sent),
        "l"
    )));
    vault.record_revoke(&done, Some(RevokeStatus::Sent), "l").unwrap();
    let stored = |d: &Deployment| vault.deployment(d.id).unwrap().unwrap();
    assert_eq!(stored(&first), done);
    assert_eq!((stored(&same).revoke, stored(&same).updated_at), (done.revoke, 300));
    assert_eq!((stored(&other), stored(&elsewhere)), (other, elsewhere));

    let kept = Deployment {
        revoke: Some(RevokeStatus::Kept(KeptReason::Failed)),
        ..same.clone()
    };
    vault.record_revoke(&kept, done.revoke, "l").unwrap();
    assert_eq!(stored(&same).revoke, kept.revoke);
    assert_eq!(stored(&first), done);
    assert_eq!(vault.deployment(Uuid::from_u128(9)).unwrap(), None);
}

#[test]
fn key_users_at_match_host_user_and_keys() {
    let (_tmp, vault) = vault();
    let (k1, k2) = (vault.generate_ed25519("a").unwrap().id, vault.generate_ed25519("b").unwrap().id);
    let make = |name: &str, host: &str, user: &str, auth: Vec<AuthRef>| {
        let mut d = draft(name, host);
        (d.user, d.auth) = (user.to_owned(), auth);
        vault.create_connection(d).unwrap().id
    };
    let a = make("a", "h.example", "u", vec![AuthRef::Password, AuthRef::Key(k1)]);
    let b = make("b", "H.example", "u", vec![AuthRef::Key(k2)]);
    make("c", "h.example", "v", vec![AuthRef::Key(k1)]);
    make("d", "other.example", "u", vec![AuthRef::Key(k1)]);
    make("e", "h.example", "u", vec![AuthRef::Password]);
    assert_eq!(vault.key_users_at(Some(("h.example", "u")), &[k1, k2]).unwrap(), [a, b]);
    assert_eq!(vault.key_users_at(Some(("h.example", "u")), &[k2]).unwrap(), [b]);
    assert!(vault.key_users_at(Some(("h.example", "u")), &[]).unwrap().is_empty());
    assert_eq!(vault.key_users_at(None, &[k1]).unwrap().len(), 3);
}

#[test]
fn deployment_target_is_normalized() {
    let (_tmp, vault) = vault();
    let c = connection(&vault);
    let key = Uuid::from_u128(5);
    let mut d = deployment(1, c.id, key);
    d.target.host = "[::1]".to_owned();
    vault.record_deployment(&d, None).unwrap();
    assert_eq!(vault.deployments_for_key(key).unwrap()[0].target.host, "::1");
    d.target.host = "Host.Example".to_owned();
    vault.record_deployment(&d, Some((d.write, d.verify))).unwrap();
    assert_eq!(vault.deployments_for_key(key).unwrap()[0].target.host, "host.example");
    for host in ["a b", "[host]", ""] {
        let bad = Deployment {
            target: Endpoint {
                host: host.to_owned(),
                port: 22,
            },
            ..deployment(2, c.id, key)
        };
        assert!(matches!(vault.record_deployment(&bad, None), Err(ConnectionError::Invalid(_))), "{host:?}");
    }
    assert_eq!(vault.deployments_for_key(key).unwrap().len(), 1);
}

#[test]
fn secrets_never_in_debug_or_errors() {
    let (_tmp, vault) = vault();
    let b = vault.create_connection(draft("b", "b.example")).unwrap();
    vault.set_connection_password(b.id, Some(SECRET)).unwrap();
    vault.set_proxy_password(b.id, Some(SECRET)).unwrap();
    vault
        .create_connection(ConnectionDraft {
            jump: vec![b.id],
            ..draft("a", "a.example")
        })
        .unwrap();
    assert_eq!(vault.connection_password(b.id).unwrap().as_deref().map(String::as_str), Some(SECRET));

    let profile = vault.get_connection(b.id).unwrap().unwrap();
    let invalid = vault.update_connection(b.id, draft("b", "a b")).unwrap_err();
    let in_use = vault.delete_connection(b.id).unwrap_err();
    assert!(matches!(invalid, ConnectionError::Invalid(_)));
    assert!(matches!(in_use, ConnectionError::InUse { .. }));
    for text in [
        format!("{profile:?}"),
        format!("{:?}", vault.get_connection(b.id)),
        format!("{invalid} {invalid:?}"),
        format!("{in_use} {in_use:?}"),
    ] {
        assert!(!text.contains(SECRET), "{text}");
    }
}

#[test]
fn promote_auth_key_conditional() {
    let (_tmp, vault) = vault();
    let key = vault.generate_ed25519("k").unwrap().id;
    let mut d = draft("c", "c.example");
    d.auth = vec![AuthRef::Password, AuthRef::Agent, AuthRef::Key(key)];
    let c = vault.create_connection(d.clone()).unwrap();
    d.port = 2200;
    let c = vault.update_connection(c.id, d).unwrap();
    assert_eq!(c.revision, 2);

    assert!(!vault.promote_auth_key(c.id, 1, key).unwrap());
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(c.clone()));

    assert!(vault.promote_auth_key(c.id, 2, key).unwrap());
    let promoted = vault.get_connection(c.id).unwrap().unwrap();
    assert_eq!((promoted.revision, promoted.edit_version), (3, c.edit_version + 1));
    assert_eq!(promoted.auth, vec![AuthRef::Key(key), AuthRef::Password, AuthRef::Agent]);
    assert!(!vault.promote_auth_key(c.id, 3, key).unwrap());
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(promoted.clone()));

    assert!(!vault.promote_auth_key(c.id, 3, Uuid::from_u128(6)).unwrap());
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(promoted));
    let added = vault.generate_ed25519("added").unwrap().id;
    assert!(vault.promote_auth_key(c.id, 3, added).unwrap());
    let inserted = vault.get_connection(c.id).unwrap().unwrap();
    assert_eq!(inserted.revision, 4);
    assert_eq!(inserted.auth, vec![AuthRef::Key(added), AuthRef::Key(key), AuthRef::Password, AuthRef::Agent]);
    assert!(matches!(vault.promote_auth_key(Uuid::from_u128(1), 1, key), Err(ConnectionError::NotFound)));
}

#[test]
fn verification_commits_with_promotion_only_on_current_route() {
    let (_tmp, vault) = vault();
    let jump = vault.create_connection(draft("j", "j.example")).unwrap();
    let mut d = draft("c", "c.example");
    d.jump = vec![jump.id];
    let c = vault.create_connection(d).unwrap();
    let key = vault.generate_ed25519("k").unwrap().id;
    let route = [(jump.id, jump.revision), (c.id, c.revision)];
    let mut record = deployment(1, c.id, key);
    record.revision = c.revision;
    record.write = WriteStatus::Written;
    record.verify = VerifyStatus::Verified;

    let mut jump_draft = draft("j", "j.example");
    jump_draft.port = 2200;
    vault.update_connection(jump.id, jump_draft).unwrap();
    assert!(!vault.record_verification(&record, None, &route).unwrap());
    assert!(vault.deployments_for_connection(c.id).unwrap().is_empty());
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(c.clone()));

    let route = [(jump.id, jump.revision + 1), (c.id, c.revision)];
    assert!(vault.record_verification(&record, None, &route).unwrap());
    assert_eq!(vault.deployments_for_connection(c.id).unwrap(), [record.clone()]);
    let promoted = vault.get_connection(c.id).unwrap().unwrap();
    assert_eq!((promoted.revision, promoted.auth.first()), (c.revision + 1, Some(&AuthRef::Key(key))));

    record.verify = VerifyStatus::Rejected;
    let route = [(jump.id, jump.revision + 1), (c.id, c.revision + 1)];
    assert!(
        vault
            .record_verification(&record, Some((WriteStatus::Written, VerifyStatus::Verified)), &route)
            .unwrap()
    );
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(promoted));
}

fn get(vault: &Vault, id: Uuid) -> ConnectionProfile {
    vault.get_connection(id).unwrap().unwrap()
}

fn passwords(vault: &Vault, id: Uuid) -> (Option<String>, Option<String>) {
    let text = |secret: Option<Zeroizing<String>>| secret.map(|secret| secret.to_string());
    (text(vault.connection_password(id).unwrap()), text(vault.proxy_password(id).unwrap()))
}

fn set(secret: &str) -> SecretChange {
    SecretChange::Set(Zeroizing::new(secret.to_owned()))
}

fn pair(login: Option<&str>, proxy: Option<&str>) -> (Option<String>, Option<String>) {
    (login.map(str::to_owned), proxy.map(str::to_owned))
}

#[test]
fn tags_favorite_roundtrip() {
    let (_tmp, vault) = vault();
    let mut d = draft("a", "a.example");
    d.tags = [" prod ", "db", "prod"].map(str::to_owned).into();
    d.favorite = true;
    let c = vault.create_connection(d.clone()).unwrap();
    assert_eq!((c.tags.as_slice(), c.favorite), (["prod".to_owned(), "db".to_owned()].as_slice(), true));
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(c.clone()));

    d.tags = vec!["web".to_owned(), "生产".to_owned(), "x".repeat(32)];
    let tagged = vault.update_connection(c.id, d.clone()).unwrap();
    assert_eq!((tagged.revision, tagged.tags.len()), (c.revision, 3));
    d.favorite = false;
    let unstarred = vault.update_connection(c.id, d.clone()).unwrap();
    assert_eq!((unstarred.revision, unstarred.favorite), (c.revision, false));
    d.tags = (0..16).map(|i| format!("t{i}")).chain(["t0".to_owned()]).collect();
    assert_eq!(vault.update_connection(c.id, d.clone()).unwrap().tags.len(), 16);

    let too_many: Vec<String> = (0..17).map(|i| format!("t{i}")).collect();
    for tags in [
        vec!["x".repeat(33)],
        vec!["a,b".to_owned()],
        too_many,
        vec!["  ".to_owned()],
        vec!["a\tb".to_owned()],
    ] {
        let bad = ConnectionDraft { tags, ..d.clone() };
        let updated = vault.update_connection(c.id, bad.clone());
        assert!(
            matches!(updated, Err(ConnectionError::Invalid(ConnectionField::Tags))),
            "{:?}: {updated:?}",
            bad.tags
        );
        assert!(matches!(vault.create_connection(bad), Err(ConnectionError::Invalid(ConnectionField::Tags))));
    }
    assert_eq!(vault.list_connections().unwrap().len(), 1);
}

fn custom_options() -> ConnectionOptions {
    ConnectionOptions {
        keepalive: 60,
        startup: "cd /srv && tmux attach".to_owned(),
        encoding: "gb18030".to_owned(),
        forward_agent: true,
        shell_integration: true,
        keep: true,
        host_key: Some(format!("SHA256:{}", "a".repeat(43))),
        install_agent: true,
    }
}

#[test]
fn connection_options_round_trip_and_invalid_updates_leave_versions_intact() {
    let (_tmp, vault) = vault();
    let defaults = ConnectionOptions {
        keepalive: 15,
        startup: String::new(),
        encoding: "UTF-8".to_owned(),
        forward_agent: false,
        shell_integration: false,
        keep: false,
        host_key: None,
        install_agent: false,
    };
    assert_eq!(ConnectionOptions::default(), defaults);
    let plain = vault.create_connection(draft("plain", "plain.example")).unwrap();
    assert_eq!(get(&vault, plain.id).options, defaults);

    let c = vault.create_connection(draft("a", "a.example")).unwrap();

    vault.touch_connection(c.id, 1_900_000_000).unwrap();
    let touched = get(&vault, c.id);
    assert_eq!(touched.last_used_at, Some(1_900_000_000));
    assert_eq!((touched.revision, touched.edit_version), (c.revision, c.edit_version));
    assert!(matches!(vault.touch_connection(Uuid::from_u128(1), 1), Err(ConnectionError::NotFound)));
    let c = touched;
    let with = |options: ConnectionOptions| ConnectionDraft {
        options,
        ..draft("a", "a.example")
    };
    let defaults = ConnectionOptions::default;
    let cases = [
        (ConnectionOptions { keepalive: 3601, ..defaults() }, "keepalive"),
        (
            ConnectionOptions {
                encoding: "latin9".to_owned(),
                ..defaults()
            },
            "encoding",
        ),
        (
            ConnectionOptions {
                startup: "x".repeat(1025),
                ..defaults()
            },
            "startup",
        ),
        (
            ConnectionOptions {
                startup: "ls\npwd".to_owned(),
                ..defaults()
            },
            "startup",
        ),
    ];
    for (options, field) in cases {
        let created = vault.create_connection(with(options.clone()));
        assert!(
            matches!(created, Err(ConnectionError::Invalid(f)) if f.as_str() == field),
            "{field}: {created:?}"
        );
        let updated = vault.update_connection(c.id, with(options));
        assert!(
            matches!(updated, Err(ConnectionError::Invalid(f)) if f.as_str() == field),
            "{field}: {updated:?}"
        );
    }
    assert_eq!(get(&vault, c.id), c);
    let limits = ConnectionOptions {
        keepalive: KEEPALIVE_MAX,
        startup: "界".repeat(STARTUP_LIMIT),
        encoding: ENCODINGS[6].to_owned(),
        forward_agent: false,
        shell_integration: true,
        keep: true,
        host_key: None,
        install_agent: false,
    };
    assert_eq!(vault.update_connection(c.id, with(limits.clone())).unwrap().options, limits);
    let c = vault
        .create_connection(ConnectionDraft {
            options: custom_options(),
            ..draft("a", "a.example")
        })
        .unwrap();
    assert_eq!(c.options, custom_options());
    assert_eq!(get(&vault, c.id).options, custom_options());
}

#[test]
fn options_require_all_current_fields_and_ignore_unknown_keys() {
    let mut options = serde_json::to_value(custom_options()).unwrap();
    options["future"] = 1.into();
    assert_eq!(serde_json::from_value::<ConnectionOptions>(options.clone()).unwrap(), custom_options());
    options.as_object_mut().unwrap().remove("keepalive");
    assert!(serde_json::from_value::<ConnectionOptions>(options).is_err());
}

#[test]
fn old_options_still_parse() {
    let old = r#"{"keepalive":15,"startup":"","encoding":"UTF-8","forward_agent":false,"shell_integration":false,"keep":false}"#;
    let options: ConnectionOptions = serde_json::from_str(old).unwrap();
    assert_eq!(options, ConnectionOptions::default());
    assert_eq!(serde_json::to_string(&options).unwrap(), old);
}

#[test]
fn setup_options_do_not_change_the_revision() {
    let (_tmp, vault) = vault();
    let c = vault.create_connection(draft("a", "a.example")).unwrap();
    let mut d = test_draft(&c);
    (d.options.host_key, d.options.install_agent) = (custom_options().host_key, true);
    let saved = vault.update_connection(c.id, d.clone()).unwrap();
    assert_eq!((saved.revision, saved.options), (c.revision, d.options));

    let expected = custom_options().host_key.unwrap();
    assert!(!vault.clear_expected_host_key(c.id, "SHA256:other").unwrap());
    assert_eq!(get(&vault, c.id).options.host_key.as_ref(), Some(&expected));
    assert!(vault.clear_expected_host_key(c.id, &expected).unwrap());
    assert!(!vault.clear_expected_host_key(c.id, &expected).unwrap());
    let cleared = get(&vault, c.id);
    assert_eq!((cleared.revision, cleared.options.host_key), (c.revision, None));
}

#[test]
fn agent_install_is_taken_once_and_only_for_the_saved_computer() {
    let (_tmp, vault) = vault();
    let mut d = draft("a", "a.example");
    (d.options.host_key, d.options.install_agent) = (custom_options().host_key, true);
    let c = vault.create_connection(d).unwrap();
    let here = Reached {
        user: c.user.clone(),
        endpoint: Endpoint {
            host: c.host.clone(),
            port: c.port,
        },
        fingerprint: c.options.host_key.clone().unwrap(),
    };
    let elsewhere: [fn(&mut Reached); 4] = [
        |other| other.user.push('x'),
        |other| other.endpoint.host.push('x'),
        |other| other.endpoint.port += 1,
        |other| other.fingerprint.push('x'),
    ];
    for change in elsewhere {
        let mut other = here.clone();
        change(&mut other);
        assert!(!vault.wants_agent_install(c.id, &other).unwrap() && !vault.take_agent_install(c.id, &other).unwrap());
    }
    assert!(vault.wants_agent_install(c.id, &here).unwrap());
    assert!(vault.take_agent_install(c.id, &here).unwrap());
    assert!(!vault.wants_agent_install(c.id, &here).unwrap() && !vault.take_agent_install(c.id, &here).unwrap());
    assert_eq!(get(&vault, c.id).revision, c.revision);
    let missing = Uuid::from_u128(1);
    assert!(matches!(vault.take_agent_install(missing, &here), Err(ConnectionError::NotFound)));

    let mut d = draft("b", "a.example");
    d.options.install_agent = true;
    let unprinted = vault.create_connection(d).unwrap();
    assert!(vault.take_agent_install(unprinted.id, &here).unwrap());
}

#[test]
fn save_connection_atomic() {
    let (_tmp, vault) = vault();
    let mut d = draft("c", "c.example");
    d.proxy = Some(ProxyConfig {
        kind: ProxyKind::Socks5,
        host: "proxy.example".to_owned(),
        port: 1080,
        user: Some("pu".to_owned()),
    });
    d.known_hosts = Some(vec![PathBuf::from("/tmp/kh")]);
    let c = vault.save_connection(None, d.clone(), None, set("pw1"), set("pp1")).unwrap();
    assert_eq!((&c.known_hosts, &c.proxy), (&d.known_hosts, &d.proxy));
    assert_eq!(passwords(&vault, c.id), pair(Some("pw1"), Some("pp1")));

    let save = |profile: &ConnectionProfile, draft: &ConnectionDraft, login| {
        vault.save_connection(Some(profile.id), draft.clone(), Some(profile.edit_version), login, SecretChange::Keep)
    };
    d.notes = "edited".to_owned();
    let saved = save(&c, &d, set("pw2")).unwrap();
    assert_eq!(
        (saved.edit_version, saved.revision, saved.notes.as_str()),
        (c.edit_version + 1, c.revision, "edited")
    );
    assert_eq!(saved.known_hosts, d.known_hosts);
    assert_eq!(passwords(&vault, c.id), pair(Some("pw2"), Some("pp1")));

    let renamed = vault
        .update_connection(
            c.id,
            ConnectionDraft {
                name: "elsewhere".to_owned(),
                ..d.clone()
            },
        )
        .unwrap();
    assert_eq!(renamed.revision, saved.revision);
    let stale = vault.save_connection(Some(c.id), d.clone(), Some(saved.edit_version), set("pw3"), SecretChange::Clear);
    assert!(matches!(stale, Err(ConnectionError::Changed)), "{stale:?}");
    assert_eq!(get(&vault, c.id), renamed);
    assert_eq!(passwords(&vault, c.id), pair(Some("pw2"), Some("pp1")));

    vault.set_connection_password(c.id, Some("pw4")).unwrap();
    let stale = save(&renamed, &d, SecretChange::Clear);
    assert!(matches!(stale, Err(ConnectionError::Changed)), "{stale:?}");
    assert_eq!(passwords(&vault, c.id), pair(Some("pw4"), Some("pp1")));

    let current = get(&vault, c.id);
    let cleared = save(&current, &d, SecretChange::Clear).unwrap();
    assert_eq!(passwords(&vault, c.id), pair(None, Some("pp1")));
    let current = save(&cleared, &d, set("pw5")).unwrap();

    d.host = "moved.example".to_owned();
    let moved = save(&current, &d, SecretChange::Keep).unwrap();
    assert_eq!(passwords(&vault, c.id), pair(None, Some("pp1")));
    let current = save(&moved, &d, set("pw6")).unwrap();

    d.proxy.as_mut().unwrap().host = "proxy2.example".to_owned();
    let proxied = save(&current, &d, SecretChange::Keep).unwrap();
    assert_eq!(passwords(&vault, c.id), pair(Some("pw6"), None));
    assert_eq!(proxied.known_hosts, Some(vec![PathBuf::from("/tmp/kh")]));

    vault.touch_connection(c.id, 1_900_000_000).unwrap();
    assert_eq!(get(&vault, c.id).edit_version, proxied.edit_version);
    assert!(matches!(
        vault.save_connection(Some(Uuid::from_u128(1)), d, Some(1), SecretChange::Keep, SecretChange::Keep),
        Err(ConnectionError::NotFound)
    ));
}

#[test]
fn regroup_bumps_version() {
    let (_tmp, vault) = vault();
    let prod = vault.create_group(None, "Prod").unwrap();
    let d = ConnectionDraft {
        group: Some(prod.id),
        ..draft("c", "c.example")
    };
    let c = vault.create_connection(d.clone()).unwrap();
    vault.delete_group(prod.id).unwrap();
    let moved = get(&vault, c.id);
    assert_eq!((moved.group, moved.revision, moved.edit_version), (None, c.revision, c.edit_version + 1));
    let stale = vault.save_connection(Some(c.id), d, Some(c.edit_version), SecretChange::Keep, SecretChange::Keep);
    assert!(matches!(stale, Err(ConnectionError::Changed)), "{stale:?}");
}

#[test]
fn new_key_reference_must_exist() {
    let (_tmp, vault) = vault();
    let key = vault.generate_ed25519("k").unwrap();
    let mut d = draft("c", "c.example");
    d.auth = vec![AuthRef::Key(key.id), AuthRef::Password];
    let c = vault.create_connection(d.clone()).unwrap();
    let mut missing = d.clone();
    missing.auth.push(AuthRef::Key(Uuid::from_u128(77)));
    assert!(matches!(
        vault.create_connection(missing.clone()),
        Err(ConnectionError::Invalid(ConnectionField::Auth))
    ));
    assert!(matches!(
        vault.update_connection(c.id, missing.clone()),
        Err(ConnectionError::Invalid(ConnectionField::Auth))
    ));
    let saved = vault.save_connection(Some(c.id), missing, Some(c.edit_version), SecretChange::Keep, SecretChange::Keep);
    assert!(matches!(saved, Err(ConnectionError::Invalid(ConnectionField::Auth))), "{saved:?}");

    vault.store.conn.execute("DELETE FROM keys WHERE id = ?1", [key.id.to_string()]).unwrap();
    d.name = "renamed".to_owned();
    let renamed = vault.update_connection(c.id, d.clone()).unwrap();
    assert_eq!((renamed.name.as_str(), renamed.auth.as_slice()), ("renamed", d.auth.as_slice()));
    d.notes = "still dangling".to_owned();
    vault
        .save_connection(Some(c.id), d, Some(renamed.edit_version), SecretChange::Keep, SecretChange::Keep)
        .unwrap();
}

#[test]
fn import_overwrite_keeps_user_fields() {
    use crate::import::{Action, Duplicate, ImportChoices, ImportGroup};
    let (_tmp, vault) = vault();
    let c = vault
        .create_connection(ConnectionDraft {
            tags: vec!["prod".to_owned()],
            favorite: true,
            options: custom_options(),
            ..draft("web", "web.example")
        })
        .unwrap();
    vault.touch_connection(c.id, 1_900_000_000).unwrap();
    let c = get(&vault, c.id);
    let batch = rokan_import::tabular::csv(
        b"name,host,user\nweb-new,web.example,root\nfresh,fresh.example,root\n",
        std::path::Path::new("/import.csv"),
    )
    .unwrap();
    let preview = vault.preview_import(&batch).unwrap();
    let Some(Duplicate::Existing {
        id, revision, edit_version, ..
    }) = preview.items[0].duplicate.clone()
    else {
        panic!("expected a duplicate: {:?}", preview.items[0]);
    };
    assert_eq!((id, revision, edit_version), (c.id, c.revision, c.edit_version));
    let choices = ImportChoices {
        actions: vec![(0, Action::Overwrite { id, revision, edit_version }), (1, Action::Create)],
        keys: vec![],
        group: ImportGroup::Keep,
    };
    let report = vault.commit_import(&batch, &choices).unwrap();
    assert_eq!(report.overwritten, [(0, c.id)]);
    let after = get(&vault, c.id);
    assert_eq!((after.name.as_str(), &after.options), ("web-new", &custom_options()));
    assert_eq!(
        (after.tags.as_slice(), after.favorite, after.last_used_at, after.created_at, after.edit_version),
        (c.tags.as_slice(), true, Some(1_900_000_000), c.created_at, c.edit_version + 1)
    );
    let fresh = get(&vault, report.created[0].1);
    assert_eq!((fresh.tags.as_slice(), fresh.favorite, fresh.last_used_at), ([].as_slice(), false, None));
    assert_eq!(fresh.options, ConnectionOptions::default());
}

#[test]
fn wipe_keeps_profiles_drops_deployments() {
    let tmp = tempfile::tempdir().unwrap();
    let keys = Arc::new(MemoryKeyStore::new());
    let open = || Vault::open(DataDir::open(tmp.path()).unwrap(), keys.clone()).unwrap();
    let OpenOutcome::Ready(vault) = open() else { panic!("expected Ready") };
    let c = connection(&vault);
    vault.set_connection_password(c.id, Some("pw")).unwrap();
    let c = get(&vault, c.id);
    vault.record_deployment(&deployment(1, c.id, Uuid::from_u128(5)), None).unwrap();
    let endpoint = Endpoint {
        host: "c.example".to_owned(),
        port: 22,
    };
    assert!(vault.trust_host_key_if_unknown(&endpoint, &host_key(1)).unwrap());
    drop(vault);

    keys.delete().unwrap();
    let OpenOutcome::RootMissing(orphan) = open() else {
        panic!("expected RootMissing")
    };
    let vault = orphan.reset(None).unwrap();
    assert_eq!(vault.get_connection(c.id).unwrap(), Some(c.clone()));
    assert_eq!(vault.trusted_host_keys(&endpoint).unwrap(), vec![host_key(1)]);
    assert!(vault.deployments_for_connection(c.id).unwrap().is_empty());
    assert!(vault.connection_password(c.id).unwrap().is_none());
}

#[test]
fn jump_change_pauses_direct_and_transitive_targets() {
    use crate::access::{DesktopTier, Scope, Tier};
    let (_tmp, v) = vault();
    let hop = v.create_connection(draft("hop", "hop.example")).unwrap();
    let middle = v
        .create_connection(ConnectionDraft {
            jump: vec![hop.id],
            ..draft("middle", "mid.example")
        })
        .unwrap();
    let group = v.create_group(None, "prod").unwrap();
    let target = v
        .create_connection(ConnectionDraft {
            group: Some(group.id),
            ..draft("target", "t.example")
        })
        .unwrap();
    v.store
        .conn
        .execute(
            "UPDATE connections SET jump=json_array(?1) WHERE id=?2",
            params![middle.id.to_string(), target.id.to_string()],
        )
        .unwrap();
    let (direct, _) = v
        .create_access_key("direct", Tier::Full, DesktopTier::None, Scope::Connections(vec![middle.id]), None)
        .unwrap();
    let (grouped, _) = v
        .create_access_key("grouped", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![group.id]), None)
        .unwrap();
    let mut change = test_draft(&hop);
    change.notes = "edited".into();
    v.update_connection(hop.id, change.clone()).unwrap();
    assert!(v.list_pauses().unwrap().is_empty());
    change.host = "new.example".into();
    v.update_connection(hop.id, change).unwrap();
    assert!(v.paused(direct.id, middle.id));
    assert!(v.paused(grouped.id, target.id));
    assert_eq!(v.list_pauses().unwrap().len(), 2);
}
