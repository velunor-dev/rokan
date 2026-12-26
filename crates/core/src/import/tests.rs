use std::fs;
use std::path::{Path, PathBuf};

use rokan_import::ssh_config::{self, SshEnv};
use rokan_import::{AuthSpec, Origin, ProxySpec, ProxyType, Record, Secret, SkipReason, Source, finalshell, tabular};
use rokan_ssh::transport::ProxyKind;
use rokan_ssh_testkit::ed25519_key;
use ssh_key::{HashAlg, LineEnding};
use zeroize::Zeroizing;

use super::plan::{HopTarget, Plan, plan};
use super::*;
use crate::connections::{AuthRef, ConnectionDraft};
use crate::testing::vault as new_vault;

pub(super) const VECTOR: &str = "AwcLDRETFx1OXQgZJNatCplesw+x/P04";

pub(super) fn record(name: &str, host: &str) -> Record {
    Record {
        name: name.to_owned(),
        host: host.to_owned(),
        port: 22,
        user: "root".to_owned(),
        group: vec![],
        notes: String::new(),
        auth: vec![AuthSpec::Password],
        jump: vec![],
        proxy: None,
        known_hosts: None,
        password: None,
        proxy_password: None,
        incomplete: vec![],
        ignored: vec![],
        origin: Origin {
            file: PathBuf::from("/import.csv"),
            line: None,
        },
    }
}

pub(super) fn batch(records: Vec<Record>) -> Batch {
    Batch {
        source: Source::Csv,
        records,
        skipped: vec![],
    }
}

pub(super) fn draft(name: &str, host: &str, auth: Vec<AuthRef>) -> ConnectionDraft {
    ConnectionDraft {
        auth,
        ..crate::testing::draft(name, host)
    }
}

pub(super) fn key_file(dir: &Path, name: &str, seed: u8, passphrase: Option<&str>) -> (PathBuf, String) {
    let key = ed25519_key(seed);
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let key = match passphrase {
        Some(passphrase) => key.encrypt(&mut ssh_key::getrandom::SysRng, passphrase).unwrap(),
        None => key,
    };
    let path = dir.join(name);
    fs::write(&path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    (path, fingerprint)
}

pub(super) fn key(path: &Path, explicit: bool) -> AuthSpec {
    AuthSpec::KeyFile {
        path: path.to_owned(),
        explicit,
    }
}

pub(super) fn item<'a>(preview: &'a ImportPreview, name: &str) -> &'a PreviewItem {
    preview.items.iter().find(|item| item.name == name).unwrap_or_else(|| panic!("no item {name}"))
}

fn planned(vault: &Vault, batch: &Batch, actions: Option<&[(usize, Action)]>) -> Plan {
    let choices = actions.map(|actions| ImportChoices {
        actions: actions.to_vec(),
        keys: vec![],
        group: ImportGroup::Keep,
    });
    plan(&vault.store.conn, &vault.list_keys().unwrap(), batch, choices.as_ref()).unwrap()
}

pub(super) fn proxy() -> ProxySpec {
    ProxySpec {
        kind: ProxyType::Socks5,
        host: "proxy.example".to_owned(),
        port: 1080,
        user: None,
    }
}

fn unusable(path: &Path, problem: KeyProblem) -> Incomplete {
    Incomplete::KeyUnusable {
        path: path.display().to_string(),
        problem,
    }
}

fn overwrite_bastion(profile: &crate::connections::ConnectionProfile) -> Action {
    Action::Overwrite {
        id: profile.id,
        revision: profile.revision,
        edit_version: profile.edit_version,
    }
}

#[test]
fn preview_reads_keys_once() {
    let (_tmp, vault) = new_vault();
    let dir = tempfile::tempdir().unwrap();
    let (new, new_fingerprint) = key_file(dir.path(), "id_new", 1, None);
    let (known, known_fingerprint) = key_file(dir.path(), "id_known", 2, None);
    let (locked, locked_fingerprint) = key_file(dir.path(), "id_locked", 3, Some("test-pass"));
    let info = vault.import_private_key("known", &fs::read_to_string(&known).unwrap(), None).unwrap();
    let mut a = record("a", "a.example");
    a.auth = vec![key(&new, true), key(&known, true)];
    let mut b = record("b", "b.example");
    b.auth = vec![key(&new, false), key(&locked, true)];
    let batch = batch(vec![a, b]);

    let preview = vault.preview_import(&batch).unwrap();
    assert_eq!(
        preview.keys,
        [
            KeyPreview {
                path: new,
                state: KeyState::Importable {
                    fingerprint: new_fingerprint,
                    encrypted: false
                }
            },
            KeyPreview {
                path: known,
                state: KeyState::InVault {
                    id: info.id,
                    fingerprint: known_fingerprint
                }
            },
            KeyPreview {
                path: locked,
                state: KeyState::Importable {
                    fingerprint: locked_fingerprint,
                    encrypted: true
                }
            },
        ]
    );
    let key = |key, explicit| AuthPreview::Key { key, explicit };
    assert_eq!(item(&preview, "a").auth, [key(0, true), key(1, true)]);
    assert_eq!(item(&preview, "b").auth, [key(0, false), key(2, true)]);
    assert!(preview.items.iter().all(|item| item.incomplete.is_empty()));

    let kept: Vec<bool> = planned(&vault, &batch, None).keys.iter().map(|key| key.key.is_some()).collect();
    assert_eq!(kept, [true, false, true]);
}

#[test]
fn missing_and_bad_keys() {
    let (_tmp, vault) = new_vault();
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let public_text = ed25519_key(1).public_key().to_openssh().unwrap();
    let missing = dir.join("id_missing");
    let garbage = dir.join("id_garbage");
    fs::write(&garbage, "garbage").unwrap();
    let public = dir.join("id_public.pub");
    fs::write(&public, &public_text).unwrap();
    let (certified, _) = key_file(dir, "id_cert", 2, None);
    fs::write(dir.join("id_cert-cert.pub"), "ssh-ed25519-cert-v01@openssh.com AAAA").unwrap();
    let agent_only = dir.join("id_agent");
    fs::write(dir.join("id_agent.pub"), &public_text).unwrap();
    let large = dir.join("id_large");
    fs::write(&large, vec![b'a'; 65 << 10]).unwrap();
    let directory = dir.join("id_dir");
    fs::create_dir(&directory).unwrap();
    let rounds = dir.join("id_rounds");
    fs::write(&rounds, crate::keys::tests::with_rounds(&ed25519_key(3), u32::MAX)).unwrap();

    let mut quiet = record("quiet", "quiet.example");
    quiet.auth = vec![key(&missing, true), AuthSpec::Password];
    let mut bad = record("bad", "bad.example");
    bad.auth = [&garbage, &public, &certified, &agent_only, &large, &directory, &rounds]
        .map(|path| key(path, true))
        .into();
    let mut defaults = record("defaults", "defaults.example");
    defaults.auth = vec![
        key(&dir.join("id_rsa"), false),
        key(&garbage, false),
        key(&certified, false),
        AuthSpec::Password,
    ];
    let preview = vault.preview_import(&batch(vec![quiet, bad, defaults])).unwrap();

    let quiet = item(&preview, "quiet");
    assert_eq!(quiet.auth, [AuthPreview::Password]);
    assert!(quiet.incomplete.is_empty());
    let bad = item(&preview, "bad");
    assert!(bad.auth.is_empty());
    assert_eq!(
        bad.incomplete,
        [
            unusable(&garbage, KeyProblem::Format),
            unusable(&public, KeyProblem::Format),
            unusable(&certified, KeyProblem::Certificate),
            unusable(&agent_only, KeyProblem::Format),
            unusable(&large, KeyProblem::TooLarge),
            unusable(&directory, KeyProblem::Unreadable),
            unusable(&rounds, KeyProblem::TooManyRounds),
            Incomplete::NoAuthMethod,
        ]
    );
    let defaults = item(&preview, "defaults");
    assert_eq!(defaults.auth, [AuthPreview::Password]);
    assert!(defaults.incomplete.is_empty());
    assert_eq!(preview.keys[0].state, KeyState::Unusable(KeyProblem::Missing));
    assert_eq!(preview.keys.len(), 9);
}

#[test]
fn duplicate_in_batch() {
    let (_tmp, vault) = new_vault();
    let dir = tempfile::tempdir().unwrap();
    let (one, _) = key_file(dir.path(), "id_one", 1, None);
    let (two, _) = key_file(dir.path(), "id_two", 2, None);
    let mut b = record("b", "same.example");
    b.origin.line = Some(2);
    b.ignored = vec!["ServerAliveInterval".to_owned()];
    let mut c = record("c", "keyed.example");
    c.auth = vec![key(&one, true)];
    let mut d = record("d", "keyed.example");
    d.auth = vec![key(&two, true)];
    let preview = vault.preview_import(&batch(vec![record("a", "same.example"), b, c, d])).unwrap();

    assert_eq!(item(&preview, "b").duplicate, Some(Duplicate::InBatch { first: 0 }));
    assert_eq!(item(&preview, "b").default_action, Action::Skip);
    for name in ["a", "c", "d"] {
        assert_eq!(item(&preview, name).duplicate, None, "{name}");
        assert_eq!(item(&preview, name).default_action, Action::Create, "{name}");
    }
}

#[test]
fn reimport_same_config_all_duplicates() {
    let (_tmp, vault) = new_vault();
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    let (work, _) = key_file(&ssh, "id_work", 1, None);
    let config = ssh.join("config");
    fs::write(
        &config,
        "Host bastion\n    HostName bastion.example\n    User admin\n    IdentityFile ~/.ssh/id_work\n\
             Host app\n    HostName App.Example\n    Port 2222\n    User deploy\n    ProxyJump bastion\n    IdentityFile ~/.ssh/id_work\n",
    )
    .unwrap();
    let env = SshEnv {
        home: home.path().to_owned(),
        local_user: "me".to_owned(),
        config,
    };
    let key = vault.import_private_key("id_work", &fs::read_to_string(&work).unwrap(), None).unwrap();
    let auth = vec![AuthRef::Agent, AuthRef::Key(key.id), AuthRef::KeyboardInteractive, AuthRef::Password];
    let bastion = vault
        .create_connection(ConnectionDraft {
            user: "admin".to_owned(),
            ..draft("bastion", "bastion.example", auth.clone())
        })
        .unwrap();
    let app = vault
        .create_connection(ConnectionDraft {
            port: 2222,
            user: "deploy".to_owned(),
            jump: vec![bastion.id],
            ..draft("app", "app.example", auth)
        })
        .unwrap();

    let preview = vault.preview_import(&ssh_config::import(&env).unwrap()).unwrap();
    assert_eq!(preview.items.len(), 2);
    for (name, existing) in [("bastion", &bastion), ("app", &app)] {
        let item = item(&preview, name);
        assert_eq!(
            item.duplicate,
            Some(Duplicate::Existing {
                id: existing.id,
                revision: 1,
                edit_version: 1,
                name: name.to_owned(),
                changes: vec![],
            }),
            "{name}"
        );
        assert_eq!(item.default_action, Action::Skip, "{name}");
    }
}

#[test]
fn fingerprint_auth() {
    let (_tmp, vault) = new_vault();
    let info = vault.generate_ed25519("k").unwrap();
    let unknown = ed25519_key(9).fingerprint(HashAlg::Sha256).to_string();
    let csv = format!(
        "name,host,user,auth\nknown,known.example,root,key:{}\nagain,again.example,root,key:{}\nunknown,unknown.example,root,key:{unknown}\n",
        info.fingerprint, info.fingerprint
    );
    let batch = tabular::csv(csv.as_bytes(), Path::new("/import.csv")).unwrap();
    let preview = vault.preview_import(&batch).unwrap();

    let key = [AuthPreview::Key { key: 0, explicit: true }];
    assert_eq!(item(&preview, "known").auth, key);
    assert_eq!(item(&preview, "again").auth, key);
    assert_eq!(
        preview.keys,
        [KeyPreview {
            path: PathBuf::new(),
            state: KeyState::InVault {
                id: info.id,
                fingerprint: info.fingerprint.clone()
            }
        }]
    );
    let unknown_item = item(&preview, "unknown");
    assert!(unknown_item.auth.is_empty());
    assert_eq!(
        unknown_item.incomplete,
        [Incomplete::KeyNotFound { fingerprint: unknown }, Incomplete::NoAuthMethod]
    );
}

#[test]
fn preview_resolves_duplicate_precedence_tracks_changes_and_pins_edit_version() {
    let (_tmp, vault) = new_vault();
    let web = vault.create_connection(draft("web", "web.example", vec![AuthRef::Password])).unwrap();
    let agent = vault.create_connection(draft("db-agent", "db.example", vec![AuthRef::Agent])).unwrap();
    let password = vault.create_connection(draft("db-password", "db.example", vec![AuthRef::Password])).unwrap();
    let mut d = record("d", "db.example");
    d.auth = vec![AuthSpec::KeyboardInteractive];
    let preview = vault
        .preview_import(&batch(vec![
            record("a", "web.example"),
            record("b", "web.example"),
            record("c", "db.example"),
            d,
        ]))
        .unwrap();

    let existing = |name| match &item(&preview, name).duplicate {
        Some(Duplicate::Existing { id, changes, .. }) => (*id, changes.clone()),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(existing("a"), (web.id, vec![]));
    assert_eq!(item(&preview, "b").duplicate, Some(Duplicate::InBatch { first: 0 }));
    assert_eq!(existing("c"), (password.id, vec![]));
    assert_eq!(existing("d"), (agent.id, vec![Change::Auth]));
    vault.update_connection(web.id, draft("web", "web.example", vec![AuthRef::Agent])).unwrap();
    let web = vault.update_connection(web.id, draft("web", "web.example", vec![AuthRef::Password])).unwrap();
    assert_eq!(web.revision, 3);
    let mut imported = record("web-imported", "WEB.example");
    imported.auth = vec![AuthSpec::Agent, AuthSpec::Password];
    imported.jump = vec![0];
    let preview = vault.preview_import(&batch(vec![record("bastion", "bastion.example"), imported])).unwrap();

    let imported = item(&preview, "web-imported");
    assert_eq!(imported.host, "web.example");
    assert_eq!(
        imported.duplicate,
        Some(Duplicate::Existing {
            id: web.id,
            revision: 3,
            edit_version: 3,
            name: "web".to_owned(),
            changes: vec![Change::Jump, Change::Auth],
        })
    );
    assert_eq!(imported.default_action, Action::Skip);
    assert_eq!(item(&preview, "bastion").default_action, Action::Create);
    let records = batch(vec![record("web-new", "web.example")]);
    let preview = vault.preview_import(&records).unwrap();
    let Some(Duplicate::Existing {
        id, revision, edit_version, ..
    }) = item(&preview, "web-new").duplicate.clone()
    else {
        panic!("expected an existing duplicate");
    };
    assert_eq!((id, revision, edit_version), (web.id, web.revision, web.edit_version));
    let choices = ImportChoices {
        actions: vec![(0, Action::Overwrite { id, revision, edit_version })],
        keys: vec![],
        group: ImportGroup::Keep,
    };
    vault.set_connection_password(web.id, Some("changed")).unwrap();
    assert!(matches!(
        vault.commit_import(&records, &choices),
        Err(ImportFailure::Choice(RejectedChoice::StalePreview))
    ));
    assert_eq!(vault.get_connection(web.id).unwrap().unwrap().name, "web");
}

#[test]
fn jump_graph() {
    let app = |hop| Record {
        jump: vec![hop],
        ..record("app", "app.example")
    };
    let bastion = || record("bastion", "bastion.example");

    let (_tmp, vault) = new_vault();
    let existing = vault.create_connection(draft("bastion", "bastion.example", vec![AuthRef::Password])).unwrap();
    let bound = batch(vec![bastion(), app(0)]);
    let preview = vault.preview_import(&bound).unwrap();
    assert_eq!(item(&preview, "bastion").default_action, Action::Skip);
    let target = item(&preview, "app");
    assert_eq!((target.jump.as_slice(), target.incomplete.as_slice()), ([0].as_slice(), [].as_slice()));
    assert_eq!(planned(&vault, &bound, None).items[1].jump, [(0, HopTarget::Existing(existing.id))]);

    let dir = tempfile::tempdir().unwrap();
    let (other_key, _) = key_file(dir.path(), "id_other", 1, None);
    let keyed = Record {
        auth: vec![key(&other_key, true)],
        ..bastion()
    };
    let preview = vault.preview_import(&batch(vec![keyed, app(0)])).unwrap();
    let target = item(&preview, "app");
    assert!(target.jump.is_empty());
    assert_eq!(target.incomplete, [Incomplete::JumpNotImported { hop: "bastion".to_owned() }]);

    let refused = Record {
        incomplete: vec![Incomplete::UnsupportedOption {
            option: "RefuseConnection".to_owned(),
            file: "/config".to_owned(),
            line: 2,
        }],
        ..bastion()
    };
    let preview = vault.preview_import(&batch(vec![refused, app(0)])).unwrap();
    assert!(matches!(item(&preview, "bastion").duplicate, Some(Duplicate::Existing { .. })));
    assert_eq!(item(&preview, "app").incomplete, [Incomplete::JumpNotImported { hop: "bastion".to_owned() }]);

    let (_tmp, vault) = new_vault();
    vault
        .create_connection(ConnectionDraft {
            proxy: Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "proxy.example".to_owned(),
                port: 1080,
                user: None,
            }),
            ..draft("bastion", "bastion.example", vec![AuthRef::Password])
        })
        .unwrap();
    let proxied = Record {
        proxy: Some(proxy()),
        ..bastion()
    };
    let preview = vault.preview_import(&batch(vec![proxied, app(0)])).unwrap();
    let target = item(&preview, "app");
    assert!(target.jump.is_empty());
    assert_eq!(target.incomplete, [Incomplete::NestedJump { hop: "bastion".to_owned() }]);

    let (_tmp, vault) = new_vault();
    let unfinished = Record {
        user: String::new(),
        incomplete: vec![Incomplete::MissingUser],
        ..bastion()
    };
    let blocked = batch(vec![unfinished, app(0)]);
    let preview = vault.preview_import(&blocked).unwrap();
    let target = item(&preview, "app");
    assert_eq!(target.jump, [0]);
    assert!(target.incomplete.is_empty());
    assert_eq!(target.blocked_by, ["bastion"]);
    assert_eq!(planned(&vault, &blocked, None).items[1].jump, [(0, HopTarget::Batch(0))]);

    let copied = batch(vec![record("a", "a.example"), record("b", "a.example"), app(1)]);
    assert_eq!(planned(&vault, &copied, None).items[2].jump, [(1, HopTarget::Batch(0))]);

    let twice = Record {
        jump: vec![1, 1],
        ..record("a", "a.example")
    };
    let proxied = Record {
        proxy: Some(proxy()),
        ..record("b", "b.example")
    };
    let preview = vault.preview_import(&batch(vec![twice, proxied])).unwrap();
    let a = item(&preview, "a");
    assert!(a.jump.is_empty());
    assert_eq!(a.incomplete, [Incomplete::InvalidValue { field: "jump".to_owned() }]);
    let b = item(&preview, "b");
    assert!(b.proxy.is_some());
    assert!(b.incomplete.is_empty());
}

#[test]
fn jump_changes_follow_resolved_hops_and_block_nested_proxies() {
    let (_tmp, vault) = new_vault();
    let bastion = vault.create_connection(draft("bastion", "bastion.example", vec![AuthRef::Password])).unwrap();
    let app = vault
        .create_connection(ConnectionDraft {
            jump: vec![bastion.id],
            ..draft("app", "app.example", vec![AuthRef::Password])
        })
        .unwrap();
    let records = batch(vec![
        Record {
            auth: vec![AuthSpec::Agent],
            ..record("bastion", "bastion.example")
        },
        Record {
            jump: vec![0],
            ..record("app", "app.example")
        },
    ]);
    let preview = vault.preview_import(&records).unwrap();
    let target = item(&preview, "app");
    assert_eq!(target.incomplete, [Incomplete::JumpNotImported { hop: "bastion".to_owned() }]);
    assert_eq!(
        target.duplicate,
        Some(Duplicate::Existing {
            id: app.id,
            revision: 1,
            edit_version: 1,
            name: "app".to_owned(),
            changes: vec![Change::Jump],
        })
    );

    let proxied = Record {
        proxy: Some(proxy()),
        ..record("bastion", "bastion.example")
    };
    let overwrite = [(0, overwrite_bastion(&bastion))];
    let plan = planned(&vault, &batch(vec![proxied]), Some(&overwrite));
    let item = &plan.items[0];
    assert_eq!(item.action, overwrite[0].1);
    assert!(item.proxy.is_none());
    assert_eq!(item.incomplete, [Incomplete::NestedJump { hop: "bastion".to_owned() }]);
}

#[test]
fn hop_binds_against_the_overwritten_route() {
    let (_tmp, vault) = new_vault();
    let bastion = vault
        .create_connection(ConnectionDraft {
            known_hosts: Some(vec![PathBuf::from("/custom/known_hosts")]),
            ..draft("bastion", "bastion.example", vec![AuthRef::Password])
        })
        .unwrap();
    let overwrite = overwrite_bastion(&bastion);
    let replacement = Record {
        notes: "replaced".to_owned(),
        ..record("bastion-new", "bastion.example")
    };
    let app = Record {
        jump: vec![0],
        ..record("app", "app.example")
    };
    let kept = batch(vec![record("bastion", "bastion.example"), replacement.clone(), app.clone()]);
    let plan = planned(&vault, &kept, Some(&[(1, overwrite), (2, Action::Create)]));
    assert!(plan.items[2].jump.is_empty());
    assert_eq!(plan.items[2].incomplete, [Incomplete::JumpNotImported { hop: "bastion".to_owned() }]);

    let (_tmp, vault) = new_vault();
    let bastion = vault.create_connection(draft("bastion", "bastion.example", vec![AuthRef::Password])).unwrap();
    let overwrite = overwrite_bastion(&bastion);
    let proxied = Record {
        proxy: Some(proxy()),
        ..record("bastion", "bastion.example")
    };
    let replacement = Record {
        proxy: Some(proxy()),
        ..replacement
    };
    let nested = batch(vec![proxied, replacement, app]);
    let plan = planned(&vault, &nested, Some(&[(1, overwrite), (2, Action::Create)]));
    assert_eq!(plan.items[1].incomplete, [Incomplete::NestedJump { hop: "bastion-new".to_owned() }]);
    let target = &plan.items[2];
    assert_eq!(target.jump, [(0, HopTarget::Existing(bastion.id))]);
    assert!(target.incomplete.is_empty());
    assert_eq!(target.blocked_by, ["bastion-new"]);
}

#[test]
fn preview_has_no_secrets() {
    let (_tmp, vault) = new_vault();
    let existing = vault.create_connection(draft("old", "old.example", vec![AuthRef::Password])).unwrap();
    vault.set_connection_password(existing.id, Some("old-password")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let conn = dir.path().join("FinalShell/conn");
    fs::create_dir_all(&conn).unwrap();
    fs::write(
            conn.join("1_connect_config.json"),
            format!(
                r#"{{"id": "1", "name": "fs", "host": "10.0.0.5", "port": 22, "user_name": "root", "password": "{VECTOR}", "conection_type": 100, "parent_id": "root", "delete_time": 0}}"#
            ),
        )
        .unwrap();
    let mut batch = finalshell::import(&dir.path().join("FinalShell")).unwrap();
    let (key_path, _) = key_file(dir.path(), "id_new", 1, None);
    batch.records.push(Record {
        group: vec!["Prod".to_owned()],
        auth: vec![key(&key_path, true), AuthSpec::Password],
        proxy: Some(proxy()),
        password: Some(Secret::plain(Zeroizing::new("hunter2".to_owned()))),
        proxy_password: Some(Secret::plain(Zeroizing::new("hunter2-proxy".to_owned()))),
        ..record("plain", "plain.example")
    });
    let counts = || {
        ["connections", "secrets", "keys", "connection_groups"].map(|table| {
            vault
                .store
                .conn
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get::<_, i64>(0))
                .unwrap()
        })
    };
    let before = counts();

    let preview = vault.preview_import(&batch).unwrap();
    assert_eq!(counts(), before);
    let text = format!("{preview:?}");
    for secret in ["hunter2", "meatshell-test", VECTOR] {
        assert!(!text.contains(secret), "{secret}");
    }
    assert!(item(&preview, "fs").has_password);
    let plain = item(&preview, "plain");
    assert!(plain.has_password && plain.has_proxy_password);
}

#[test]
fn invalid_proxy_user_imports_as_an_incomplete_connection() {
    let (_tmp, vault) = new_vault();
    let csv = format!(
        "host,user,proxy\ngood,root,http://{}@p:80\nbad,root,socks5://{}@p:1080\n",
        "a".repeat(300),
        "é".repeat(128)
    );
    let batch = tabular::csv(csv.as_bytes(), Path::new("/import.csv")).unwrap();
    let preview = vault.preview_import(&batch).unwrap();
    let good = &preview.items[0];
    let bad = &preview.items[1];
    assert!(good.incomplete.is_empty());
    assert_eq!(good.proxy.as_ref().unwrap().kind, ProxyKind::Http);
    assert_eq!(good.default_action, Action::Create);
    assert_eq!(bad.incomplete, [Incomplete::InvalidValue { field: "proxy".into() }]);
    assert!(bad.proxy.is_none());
    assert_eq!(bad.default_action, Action::Create);
    let report = committed_as_previewed(&vault, &batch, &preview);
    assert_eq!(report.created.len(), 2);
    assert_eq!(report.incomplete, [1]);
}

fn committed_as_previewed(vault: &Vault, batch: &Batch, preview: &ImportPreview) -> ImportReport {
    let choices = ImportChoices {
        actions: preview.items.iter().map(|item| (item.index, item.default_action)).collect(),
        keys: vec![],
        group: ImportGroup::Keep,
    };
    let report = vault.commit_import(batch, &choices).unwrap();
    for &(index, id) in &report.created {
        let stored = vault.get_connection(id).unwrap().unwrap();
        let item = &preview.items[index];
        assert_eq!((&stored.host, &stored.proxy, &stored.incomplete), (&item.host, &item.proxy, &item.incomplete));
    }
    report
}

#[test]
fn invalid_proxy_hosts_and_user_controls_drop_only_the_proxy() {
    let (_tmp, vault) = new_vault();
    let json = br#"{"format":"rokan-connections","version":1,"connections":[
            {"host":"parsed","user":"root","proxy":{"type":"http","host":"p","port":80,"user":"a\nb"}}
        ]}"#;
    let mut batch = tabular::json(json.as_slice(), Path::new("/import.json")).unwrap();
    let mut structured = record("structured", "structured");
    structured.proxy = Some(ProxySpec {
        user: Some("a\nb".into()),
        ..proxy()
    });
    batch.records.push(structured);
    let mut bad_host = record("bad-proxy-host", "target");
    bad_host.proxy = Some(ProxySpec {
        host: "bad host".into(),
        ..proxy()
    });
    batch.records.push(bad_host);

    let preview = vault.preview_import(&batch).unwrap();
    assert_eq!(preview.items.len(), 3);
    for item in &preview.items {
        assert_eq!(item.incomplete, [Incomplete::InvalidValue { field: "proxy".into() }]);
        assert!(item.proxy.is_none());
        assert_eq!(item.default_action, Action::Create);
    }
    let report = committed_as_previewed(&vault, &batch, &preview);
    assert_eq!(report.created.len(), 3);
    assert_eq!(report.incomplete, [0, 1, 2]);
}

#[test]
fn credential_uri_host_not_in_preview() {
    let (_tmp, vault) = new_vault();
    let csv = tabular::csv(
        b"name,host,user\n,ssh://u:hunter2@h,root\nnamed,ssh://u:hunter2@h,root\n",
        Path::new("/import.csv"),
    )
    .unwrap();
    let json = tabular::json(
        br#"{"format": "rokan-connections", "version": 1, "connections": [
                {"host": "ssh://u:hunter2@h", "user": "root"}, {"name": "named", "host": "ssh://u:hunter2@h", "user": "root"}
            ]}"#,
        Path::new("/import.json"),
    )
    .unwrap();
    for batch in [csv, json] {
        let preview = vault.preview_import(&batch).unwrap();
        let text = format!("{batch:?} {preview:?}");
        assert!(!text.contains("hunter2"), "{text}");
        assert!(preview.items.is_empty());
        let skipped: Vec<_> = preview.skipped.iter().map(|skipped| (skipped.name.as_str(), skipped.reason)).collect();
        assert_eq!(skipped, [("", SkipReason::InvalidHost), ("named", SkipReason::InvalidHost)]);
    }
}
