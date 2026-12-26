use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_import::ssh_config::{self, SshEnv};
use rokan_import::{AuthSpec, Incomplete, KeyProblem, ProxySpec, ProxyType, Record, Secret, finalshell};
use rokan_ssh::Endpoint;
use rokan_ssh::channel::{ChannelEvent, ChannelOwner};
use rokan_ssh::transport::ProxyKind;
use rokan_ssh_testkit::{ServerConfig, TestServer, ed25519_key};
use rusqlite::types::Value;
use ssh_key::LineEnding;
use tokio::runtime::Handle;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::timeout;

use super::*;
use crate::connections::{AuthRef, ConnectionDraft, ConnectionError, ConnectionProfile, ProxyConfig, validate_in};
use crate::groups::find_or_create_group;
use crate::import::tests::{VECTOR, batch, draft, item, key, key_file, proxy, record};
use crate::import::{Duplicate, ImportPreview, KeyState};
use crate::ssh::manager_tests::Prompts;
use crate::ssh::{ConnectionManager, Mode, Settings};
use crate::testing::{draft_of, server_key, vault as new_vault};

fn confirm(preview: &ImportPreview) -> Vec<KeyChoice> {
    preview
        .keys
        .iter()
        .filter(|key| !key.path.as_os_str().is_empty())
        .filter_map(|key| {
            let (fingerprint, vault_key) = match &key.state {
                KeyState::InVault { id, fingerprint } => (fingerprint, Some(*id)),
                KeyState::Importable { fingerprint, .. } => (fingerprint, None),
                KeyState::Unusable(_) => return None,
            };
            Some(KeyChoice {
                path: key.path.clone(),
                fingerprint: fingerprint.clone(),
                vault_key,
                import: true,
                passphrase: None,
            })
        })
        .collect()
}

fn defaults(preview: &ImportPreview) -> ImportChoices {
    ImportChoices {
        actions: preview.items.iter().map(|item| (item.index, item.default_action)).collect(),
        keys: confirm(preview),
        group: ImportGroup::Keep,
    }
}

fn commit_defaults(vault: &Vault, batch: &Batch) -> ImportReport {
    let preview = vault.preview_import(batch).unwrap();
    vault.commit_import(batch, &defaults(&preview)).unwrap()
}

fn actions(actions: Vec<(usize, Action)>) -> ImportChoices {
    ImportChoices {
        actions,
        keys: vec![],
        group: ImportGroup::Keep,
    }
}

fn overwrite(profile: &ConnectionProfile) -> Action {
    Action::Overwrite {
        id: profile.id,
        revision: profile.revision,
        edit_version: profile.edit_version,
    }
}

fn get(vault: &Vault, id: Uuid) -> ConnectionProfile {
    vault.get_connection(id).unwrap().unwrap()
}

fn password(vault: &Vault, id: Uuid) -> Option<String> {
    vault.connection_password(id).unwrap().map(|password| password.to_string())
}

fn proxy_password(vault: &Vault, id: Uuid) -> Option<String> {
    vault.proxy_password(id).unwrap().map(|password| password.to_string())
}

fn plain(text: &str) -> Option<Secret> {
    Some(Secret::plain(Zeroizing::new(text.to_owned())))
}

fn snapshot(vault: &Vault) -> Vec<Vec<Vec<Value>>> {
    ["connections", "secrets", "keys", "connection_groups"]
        .map(|table| {
            let mut stmt = vault.store.conn.prepare(&format!("SELECT * FROM {table} ORDER BY rowid")).unwrap();
            let columns = stmt.column_count();
            let rows = stmt
                .query_map([], |row| (0..columns).map(|column| row.get::<_, Value>(column)).collect())
                .unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        })
        .into()
}

fn rejected(vault: &Vault, batch: &Batch, choices: &ImportChoices) -> RejectedChoice {
    let before = snapshot(vault);
    let reason = match vault.commit_import(batch, choices) {
        Err(ImportFailure::Choice(reason)) => reason,
        other => panic!("expected a rejection, got {other:?}"),
    };
    assert_eq!(snapshot(vault), before);
    reason
}

fn ssh_import(home: &Path, config: &str) -> Batch {
    let path = home.join(".ssh/config");
    fs::create_dir_all(home.join(".ssh")).unwrap();
    fs::write(&path, config).unwrap();
    ssh_config::import(&SshEnv {
        home: home.to_owned(),
        local_user: "me".to_owned(),
        config: path,
    })
    .unwrap()
}

fn grouped(name: &str, host: &str, group: &[&str]) -> Record {
    Record {
        group: group.iter().map(|&name| name.to_owned()).collect(),
        ..record(name, host)
    }
}

fn app_via_first_hop() -> Record {
    Record {
        jump: vec![0],
        ..record("app", "app.example")
    }
}

fn password_profile(vault: &Vault, name: &str, host: &str) -> ConnectionProfile {
    vault.create_connection(draft(name, host, vec![AuthRef::Password])).unwrap()
}

#[test]
fn commit_creates_everything_once() {
    let (_tmp, vault) = new_vault();
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    let (work, fingerprint) = key_file(&ssh, "id_work", 1, None);
    fs::copy(&work, ssh.join("id_ed25519")).unwrap();
    let batch = ssh_import(
        home.path(),
        "Host bastion\n    HostName bastion.example\n    User admin\n    IdentityFile ~/.ssh/id_work\n\
             Host app\n    HostName app.example\n    User deploy\n    ProxyJump bastion\n    IdentityFile ~/.ssh/id_work\n\
             Host plain\n    HostName plain.example\n    User root\n",
    );
    let report = commit_defaults(&vault, &batch);

    let keys = vault.list_keys().unwrap();
    assert_eq!(keys.len(), 1);
    assert_eq!((keys[0].name.as_str(), keys[0].fingerprint.as_str()), ("id_work", fingerprint.as_str()));
    assert!(keys[0].public_openssh.ends_with(" test"));
    assert_eq!(report.keys_imported, [(work, keys[0].id)]);
    let ids: HashMap<&str, Uuid> = report.created.iter().map(|&(index, id)| (batch.records[index].name.as_str(), id)).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(get(&vault, ids["app"]).jump, [ids["bastion"]]);
    for name in ["bastion", "app", "plain"] {
        assert!(get(&vault, ids[name]).auth.contains(&AuthRef::Key(keys[0].id)), "{name}");
    }
    assert!(report.overwritten.is_empty() && report.password_failed.is_empty() && report.incomplete.is_empty());
}

#[test]
fn passphrase_handling() {
    let dir = tempfile::tempdir().unwrap();
    let (locked, _) = key_file(dir.path(), "id_locked", 3, Some("test-pass"));
    let records = batch(vec![
        Record {
            auth: vec![key(&locked, true), AuthSpec::Password],
            ..record("locked", "locked.example")
        },
        record("other", "other.example"),
    ]);
    let run = |import: bool, passphrase: Option<&str>| {
        let (tmp, vault) = new_vault();
        let mut choices = defaults(&vault.preview_import(&records).unwrap());
        choices.keys[0].import = import;
        choices.keys[0].passphrase = passphrase.map(|passphrase| Zeroizing::new(passphrase.to_owned()));
        let report = vault.commit_import(&records, &choices).unwrap();
        assert_eq!(report.created.len(), 2);
        assert!(get(&vault, report.created[1].1).incomplete.is_empty());
        let profile = get(&vault, report.created[0].1);
        (tmp, vault, report, profile)
    };

    for (import, passphrase, problem) in [
        (true, None, KeyProblem::NeedsPassphrase),
        (true, Some("wrong"), KeyProblem::BadPassphrase),
        (false, Some("test-pass"), KeyProblem::Skipped),
    ] {
        let (_tmp, vault, report, profile) = run(import, passphrase);
        assert_eq!(
            profile.incomplete,
            [Incomplete::KeyUnusable {
                path: locked.display().to_string(),
                problem
            }],
            "{problem:?}"
        );
        assert_eq!(profile.auth, [AuthRef::Password]);
        assert_eq!(report.incomplete, [0]);
        assert!(report.keys_imported.is_empty() && vault.list_keys().unwrap().is_empty());
    }

    let (_tmp, vault, report, profile) = run(true, Some("test-pass"));
    let keys = vault.list_keys().unwrap();
    assert_eq!(report.keys_imported, [(locked, keys[0].id)]);
    assert_eq!(profile.auth, [AuthRef::Key(keys[0].id), AuthRef::Password]);
    assert!(profile.incomplete.is_empty() && report.incomplete.is_empty());
    assert!(!vault.private_key(keys[0].id).unwrap().is_encrypted());
}

#[test]
fn stale_previews_reject_key_file_vault_and_profile_changes() {
    let stale = |vault: &Vault, batch: &Batch, choices: &ImportChoices| assert_eq!(rejected(vault, batch, choices), RejectedChoice::StalePreview);
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = key_file(dir.path(), "id_work", 1, None);
    let text = fs::read_to_string(&path).unwrap();
    let keyed = batch(vec![Record {
        auth: vec![key(&path, true)],
        ..record("keyed", "keyed.example")
    }]);

    let (_tmp, vault) = new_vault();
    let importable = defaults(&vault.preview_import(&keyed).unwrap());
    assert_eq!(importable.keys[0].vault_key, None);
    vault.import_private_key("elsewhere", &text, None).unwrap();
    stale(&vault, &keyed, &importable);

    let (_tmp, mut vault) = new_vault();
    let first = vault.import_private_key("first", &text, None).unwrap();
    let in_vault = defaults(&vault.preview_import(&keyed).unwrap());
    assert_eq!(in_vault.keys[0].vault_key, Some(first.id));
    vault.delete_key(first.id).unwrap();
    stale(&vault, &keyed, &in_vault);
    vault.import_private_key("again", &text, None).unwrap();
    stale(&vault, &keyed, &in_vault);
    let (_tmp, vault) = new_vault();

    let (other, _) = key_file(dir.path(), "id_other", 2, None);
    let (known, _) = key_file(dir.path(), "id_known", 3, None);
    vault.import_private_key("known", &fs::read_to_string(&known).unwrap(), None).unwrap();

    let choices = defaults(&vault.preview_import(&keyed).unwrap());
    fs::copy(&other, &path).unwrap();
    stale(&vault, &keyed, &choices);
    fs::copy(&known, &path).unwrap();
    stale(&vault, &keyed, &choices);
    fs::remove_file(&path).unwrap();
    stale(&vault, &keyed, &choices);

    let web = password_profile(&vault, "web", "web.example");
    let records = batch(vec![record("web", "web.example"), record("new", "new.example")]);
    let choices = actions(vec![(0, overwrite(&web)), (1, Action::Create)]);
    vault.update_connection(web.id, draft("web", "web.example", vec![AuthRef::Agent])).unwrap();
    stale(&vault, &records, &choices);
    let choices = actions(vec![(0, overwrite(&get(&vault, web.id))), (1, Action::Create)]);
    password_profile(&vault, "new", "new.example");
    stale(&vault, &records, &choices);
}

#[test]
fn passphrase_checked_per_path() {
    let dir = tempfile::tempdir().unwrap();
    let (plain_path, _) = key_file(dir.path(), "id_plain", 1, None);
    let (locked, _) = key_file(dir.path(), "id_locked", 1, Some("test-pass"));
    let uses_plain = Record {
        auth: vec![key(&plain_path, true)],
        ..record("plain", "plain.example")
    };
    let uses_locked = Record {
        auth: vec![key(&locked, true), AuthSpec::Password],
        ..record("locked", "locked.example")
    };
    for (passphrase, problem) in [(None, KeyProblem::NeedsPassphrase), (Some("wrong"), KeyProblem::BadPassphrase)] {
        for records in [vec![uses_plain.clone(), uses_locked.clone()], vec![uses_locked.clone(), uses_plain.clone()]] {
            let (_tmp, vault) = new_vault();
            let records = batch(records);
            let mut choices = defaults(&vault.preview_import(&records).unwrap());
            for choice in choices.keys.iter_mut().filter(|choice| choice.path == locked) {
                choice.passphrase = passphrase.map(|passphrase| Zeroizing::new(passphrase.to_owned()));
            }
            let report = vault.commit_import(&records, &choices).unwrap();
            let profile = |name: &str| {
                let &(_, id) = report.created.iter().find(|&&(index, _)| records.records[index].name == name).unwrap();
                get(&vault, id)
            };
            let keys = vault.list_keys().unwrap();
            assert_eq!(report.keys_imported, [(plain_path.clone(), keys[0].id)]);
            assert_eq!(profile("plain").auth, [AuthRef::Key(keys[0].id)]);
            let locked_profile = profile("locked");
            assert_eq!(locked_profile.auth, [AuthRef::Password], "{problem:?}");
            assert_eq!(
                locked_profile.incomplete,
                [Incomplete::KeyUnusable {
                    path: locked.display().to_string(),
                    problem
                }]
            );
        }
    }
}

#[test]
fn unticked_key_rebinds_hop() {
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = key_file(dir.path(), "id_work", 1, None);
    let keyed = |name: &str| Record {
        auth: vec![key(&path, true)],
        ..record(name, "bastion.example")
    };
    let records = batch(vec![
        keyed("bastion"),
        Record {
            notes: "replaced".to_owned(),
            ..keyed("bastion-new")
        },
        app_via_first_hop(),
    ]);
    for import in [true, false] {
        let (_tmp, vault) = new_vault();
        let bastion = password_profile(&vault, "bastion", "bastion.example");
        let mut choices = defaults(&vault.preview_import(&records).unwrap());
        choices.actions = vec![(1, overwrite(&bastion)), (2, Action::Create)];
        choices.keys[0].import = import;
        let report = vault.commit_import(&records, &choices).unwrap();
        let app = get(&vault, report.created[0].1);
        let bastion = get(&vault, bastion.id);
        if import {
            assert_eq!(app.jump, [bastion.id]);
            assert!(app.incomplete.is_empty() && bastion.incomplete.is_empty());
        } else {
            assert!(bastion.auth.is_empty());
            assert!(app.jump.is_empty());
            assert_eq!(app.incomplete, [Incomplete::JumpNotImported { hop: "bastion".to_owned() }]);
        }
    }
}

#[test]
fn hop_key_change_is_stale() {
    let dir = tempfile::tempdir().unwrap();
    let (k1, _) = key_file(dir.path(), "k1", 1, None);
    let (k2, _) = key_file(dir.path(), "k2", 2, None);
    let (_tmp, vault) = new_vault();
    let k1_info = vault.import_private_key("k1", &fs::read_to_string(&k1).unwrap(), None).unwrap();
    let k2_info = vault.import_private_key("k2", &fs::read_to_string(&k2).unwrap(), None).unwrap();
    let a = vault.create_connection(draft("a", "bastion.example", vec![AuthRef::Key(k1_info.id)])).unwrap();
    vault.create_connection(draft("b", "bastion.example", vec![AuthRef::Key(k2_info.id)])).unwrap();
    let hop_key = dir.path().join("id_hop");
    fs::copy(&k1, &hop_key).unwrap();
    let records = batch(vec![
        Record {
            auth: vec![key(&hop_key, true)],
            ..record("bastion", "bastion.example")
        },
        app_via_first_hop(),
    ]);
    let preview = vault.preview_import(&records).unwrap();
    assert!(matches!(item(&preview, "bastion").duplicate, Some(Duplicate::Existing { id, .. }) if id == a.id));
    assert!(item(&preview, "app").incomplete.is_empty());
    let choices = defaults(&preview);
    fs::copy(&k2, &hop_key).unwrap();
    assert_eq!(rejected(&vault, &records, &choices), RejectedChoice::StalePreview);
}

#[test]
fn skipping_a_locked_key_preserves_jump_and_overwrite_choices() {
    let dir = tempfile::tempdir().unwrap();
    let (locked, _) = key_file(dir.path(), "id_locked", 3, Some("test-pass"));
    let (_tmp, vault) = new_vault();
    let records = batch(vec![
        Record {
            auth: vec![key(&locked, true), AuthSpec::Password],
            ..record("hop", "hop.example")
        },
        app_via_first_hop(),
    ]);
    let mut choices = defaults(&vault.preview_import(&records).unwrap());
    choices.actions = vec![(1, Action::Create)];
    choices.keys[0].passphrase = Some(Zeroizing::new("wrong".to_owned()));
    let planned = plan(&vault.store.conn, &[], &records, Some(&choices)).unwrap();
    assert!(planned.keys.iter().all(|key| key.refused.is_none()));
    assert!(
        planned
            .items
            .iter()
            .flat_map(|item| &item.incomplete)
            .all(|reason| !matches!(reason, Incomplete::KeyUnusable { .. }))
    );

    let report = vault.commit_import(&records, &choices).unwrap();
    assert_eq!(report.created.len(), 1);
    assert!(report.keys_imported.is_empty() && vault.list_keys().unwrap().is_empty());
    assert_eq!(
        get(&vault, report.created[0].1).incomplete,
        [Incomplete::JumpNotImported { hop: "hop".to_owned() }]
    );

    let a = password_profile(&vault, "a", "web.example");
    let b = vault.create_connection(draft("b", "web.example", vec![AuthRef::Agent])).unwrap();
    let other = password_profile(&vault, "other", "other.example");
    let records = batch(vec![Record {
        auth: vec![key(&locked, true), AuthSpec::Agent],
        ..record("web", "web.example")
    }]);
    let preview = vault.preview_import(&records).unwrap();
    assert!(matches!(preview.items[0].duplicate, Some(Duplicate::Existing { id, .. }) if id == a.id));
    let mut choices = defaults(&preview);
    choices.actions = vec![(0, overwrite(&other))];
    assert_eq!(rejected(&vault, &records, &choices), RejectedChoice::StalePreview);

    choices.actions = vec![(0, overwrite(&a))];
    let report = vault.commit_import(&records, &choices).unwrap();
    assert_eq!(report.overwritten, [(0, a.id)]);
    let a = get(&vault, a.id);
    assert_eq!(a.auth, [AuthRef::Agent]);
    assert_eq!(
        a.incomplete,
        [Incomplete::KeyUnusable {
            path: locked.display().to_string(),
            problem: KeyProblem::NeedsPassphrase
        }]
    );
    assert_eq!(get(&vault, b.id), b);
}

#[test]
fn unnamed_finalshell_folder_commits() {
    let (_tmp, vault) = new_vault();
    let dir = tempfile::tempdir().unwrap();
    let conn = dir.path().join("conn");
    for (path, text) in [
        ("t/folder.json", r#"{"id": "t", "name": "Top", "parent_id": "root", "delete_time": 0}"#),
        ("u/folder.json", r#"{"id": "u", "parent_id": "t", "delete_time": 0}"#),
        (
            "1_connect_config.json",
            r#"{"name": "web", "host": "10.0.0.5", "user_name": "root", "parent_id": "u", "delete_time": 0}"#,
        ),
    ] {
        let path = conn.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let batch = finalshell::import(dir.path()).unwrap();
    let report = commit_defaults(&vault, &batch);
    let groups = vault.list_groups().unwrap();
    let names: Vec<_> = groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["Top"]);
    assert_eq!(get(&vault, report.created[0].1).group, Some(groups[0].id));
}

#[test]
fn bad_choices_rejected() {
    let (_tmp, vault) = new_vault();
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = key_file(dir.path(), "id_work", 1, None);
    let web = password_profile(&vault, "web", "web.example");
    let records = batch(vec![
        record("a", "web.example"),
        record("b", "web.example"),
        Record {
            auth: vec![key(&path, true)],
            ..record("keyed", "keyed.example")
        },
    ]);
    for (choices, want) in [
        (vec![(3, Action::Create)], RejectedChoice::BadIndex),
        (vec![(2, Action::Create), (2, Action::Skip)], RejectedChoice::BadIndex),
        (vec![(0, overwrite(&web)), (1, overwrite(&web))], RejectedChoice::OverwriteTwice),
        (vec![(2, Action::Create)], RejectedChoice::KeyNotConfirmed),
    ] {
        assert_eq!(rejected(&vault, &records, &actions(choices)), want, "{want:?}");
    }
}

#[test]
fn finalshell_passwords_decrypted_at_commit() {
    let (_tmp, vault) = new_vault();
    let existing = password_profile(&vault, "over", "10.0.0.7");
    vault.set_connection_password(existing.id, Some("old")).unwrap();
    let existing = get(&vault, existing.id);
    let dir = tempfile::tempdir().unwrap();
    let conn = dir.path().join("conn");
    fs::create_dir(&conn).unwrap();
    for (id, name, host, password) in [
        ("1", "good", "10.0.0.5", VECTOR),
        ("2", "bad", "10.0.0.6", "not-base64!"),
        ("3", "over", "10.0.0.7", "not-base64!"),
    ] {
        fs::write(
                conn.join(format!("{id}_connect_config.json")),
                format!(
                    r#"{{"id": "{id}", "name": "{name}", "host": "{host}", "port": 22, "user_name": "root", "password": "{password}", "conection_type": 100, "parent_id": "root", "delete_time": 0}}"#
                ),
            )
            .unwrap();
    }
    let batch = finalshell::import(dir.path()).unwrap();
    let preview = vault.preview_import(&batch).unwrap();
    let index = |name| item(&preview, name).index;
    let choices = actions(vec![
        (index("good"), Action::Create),
        (index("bad"), Action::Create),
        (index("over"), overwrite(&existing)),
    ]);
    let report = vault.commit_import(&batch, &choices).unwrap();

    let created = |name| report.created.iter().find(|&&(at, _)| at == index(name)).unwrap().1;
    assert_eq!(password(&vault, created("good")).as_deref(), Some("meatshell-test"));
    assert_eq!(get(&vault, created("bad")).name, "bad");
    assert_eq!(password(&vault, created("bad")), None);
    assert_eq!(report.overwritten, [(index("over"), existing.id)]);
    assert_eq!(password(&vault, existing.id).as_deref(), Some("old"));
    let mut failed = vec![index("bad"), index("over")];
    failed.sort_unstable();
    assert_eq!(report.password_failed, failed);
}

#[test]
fn overwrite_keeps_id_and_password() {
    let (_tmp, vault) = new_vault();
    let web = password_profile(&vault, "web", "web.example");
    vault.set_connection_password(web.id, Some("old")).unwrap();
    let commit = |name: &str| {
        let records = batch(vec![Record {
            auth: vec![AuthSpec::Agent],
            ..record(name, "web.example")
        }]);
        let report = vault.commit_import(&records, &actions(vec![(0, overwrite(&get(&vault, web.id)))])).unwrap();
        assert_eq!(report.overwritten, [(0, web.id)]);
        get(&vault, web.id)
    };

    let (key, _) = vault
        .create_access_key(
            "test",
            crate::access::Tier::ReadOnly,
            crate::access::DesktopTier::None,
            crate::access::Scope::Connections(vec![web.id]),
            None,
        )
        .unwrap();
    let first = commit("web-imported");
    assert!(vault.paused(key.id, web.id));
    vault.confirm_pause(key.id, web.id).unwrap();
    assert_eq!(
        (first.name.as_str(), first.auth.as_slice(), first.revision),
        ("web-imported", [AuthRef::Agent].as_slice(), 2)
    );
    assert_eq!(password(&vault, web.id).as_deref(), Some("old"));
    let second = commit("web-again");
    assert!(!vault.paused(key.id, web.id));
    assert_eq!((second.name.as_str(), second.revision), ("web-again", 2));
    assert_eq!(vault.list_connections().unwrap().len(), 1);
}

#[test]
fn overwrite_proxy_password() {
    let socks = |host: &str| ProxySpec {
        kind: ProxyType::Socks5,
        host: host.to_owned(),
        port: 1080,
        user: Some("u".to_owned()),
    };
    let cases = [
        ("same proxy", Some(socks("p1.example")), None, false, Some("pp-old")),
        ("other proxy", Some(socks("p2.example")), None, false, None),
        ("no proxy", None, None, false, None),
        ("new password", Some(socks("p1.example")), plain("pp-new"), false, Some("pp-new")),
        ("proxy cleared", Some(socks("p1.example")), plain("pp-new"), true, None),
    ];
    for (case, proxy, proxy_secret, used_as_hop, expected) in cases {
        let (_tmp, vault) = new_vault();
        let web = vault
            .create_connection(ConnectionDraft {
                proxy: Some(ProxyConfig {
                    kind: ProxyKind::Socks5,
                    host: "p1.example".to_owned(),
                    port: 1080,
                    user: Some("u".to_owned()),
                }),
                ..draft("web", "web.example", vec![AuthRef::Password])
            })
            .unwrap();
        vault.set_proxy_password(web.id, Some("pp-old")).unwrap();
        let web = get(&vault, web.id);
        let mut records = vec![Record {
            proxy,
            proxy_password: proxy_secret,
            ..record("web", "web.example")
        }];
        let mut chosen = vec![(0, overwrite(&web))];
        if used_as_hop {
            records.push(app_via_first_hop());
            chosen.push((1, Action::Create));
        }
        vault.commit_import(&batch(records), &actions(chosen)).unwrap();
        assert_eq!(proxy_password(&vault, web.id).as_deref(), expected, "{case}");
        if used_as_hop {
            let web = get(&vault, web.id);
            assert!(web.proxy.is_none());
            assert_eq!(web.incomplete, [Incomplete::NestedJump { hop: "web".to_owned() }]);
        }
    }
}

#[test]
fn stale_reference_order() {
    let (_tmp, vault) = new_vault();
    let b = password_profile(&vault, "b", "b.example");
    let a = vault
        .create_connection(ConnectionDraft {
            jump: vec![b.id],
            ..draft("a", "a.example", vec![AuthRef::Password])
        })
        .unwrap();
    let records = batch(vec![
        Record {
            proxy: Some(proxy()),
            ..record("b", "b.example")
        },
        Record {
            jump: vec![2],
            ..record("a", "a.example")
        },
        record("c", "c.example"),
    ]);
    let report = vault
        .commit_import(&records, &actions(vec![(0, overwrite(&b)), (1, overwrite(&a)), (2, Action::Create)]))
        .unwrap();
    assert_eq!(get(&vault, a.id).jump, [report.created[0].1]);
    let b = get(&vault, b.id);
    assert!(b.proxy.is_some() && b.incomplete.is_empty());
}

#[test]
fn unticking_last_key() {
    let (_tmp, vault) = new_vault();
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join(".ssh")).unwrap();
    let (path, _) = key_file(&home.path().join(".ssh"), "id_ed25519", 1, None);
    let records = ssh_import(
        home.path(),
        "Host k\n    HostName k.example\n    User root\n    PreferredAuthentications publickey\n    IdentityAgent none\n",
    );
    assert!(records.records[0].auth.contains(&key(&path, false)));
    let mut choices = defaults(&vault.preview_import(&records).unwrap());
    assert_eq!(choices.keys.len(), 1);
    choices.keys[0].import = false;
    let report = vault.commit_import(&records, &choices).unwrap();
    let k = get(&vault, report.created[0].1);
    assert!(k.auth.is_empty());
    assert_eq!(k.incomplete, [Incomplete::NoAuthMethod]);
    assert_eq!(report.incomplete, [0]);
    assert!(vault.list_keys().unwrap().is_empty());
}

#[test]
fn skipped_hops_reuse_existing_routes_and_reject_nested_overwrites() {
    let records = batch(vec![record("bastion", "bastion.example"), app_via_first_hop()]);
    let only_app = actions(vec![(1, Action::Create)]);

    let (_tmp, vault) = new_vault();
    let bastion = password_profile(&vault, "bastion", "bastion.example");
    let report = vault.commit_import(&records, &only_app).unwrap();
    let app = get(&vault, report.created[0].1);
    assert_eq!(app.jump, [bastion.id]);
    assert!(app.incomplete.is_empty());
    {
        let records = batch(vec![
            record("gw", "gw.example"),
            Record {
                jump: vec![0],
                ..record("bastion", "bastion.example")
            },
        ]);
        vault
            .commit_import(&records, &actions(vec![(0, Action::Create), (1, overwrite(&bastion))]))
            .unwrap();
        let bastion = get(&vault, bastion.id);
        assert!(bastion.jump.is_empty());
        assert_eq!(bastion.incomplete, [Incomplete::NestedJump { hop: "bastion".to_owned() }]);
        assert_eq!(get(&vault, app.id), app);
        validate_in(&vault.store.conn, Some(&app), draft_of(&app)).unwrap();
    }
    let (_tmp, vault) = new_vault();
    let report = vault.commit_import(&records, &only_app).unwrap();
    assert_eq!(report.created.len(), 1);
    let app = get(&vault, report.created[0].1);
    assert!(app.jump.is_empty());
    assert_eq!(app.incomplete, [Incomplete::JumpNotImported { hop: "bastion".to_owned() }]);
    assert_eq!(report.incomplete, [1]);
}

#[test]
fn groups_created_only_for_imported() {
    let (_tmp, vault) = new_vault();

    let first = batch(vec![grouped("db", "db.example", &["Prod", "DB"]), grouped("web", "web.example", &["Staging"])]);
    let report = vault.commit_import(&first, &actions(vec![(0, Action::Create)])).unwrap();
    let groups = vault.list_groups().unwrap();
    let summary: Vec<_> = groups.iter().map(|group| (group.parent, group.name.as_str())).collect();
    assert_eq!(summary, [(None, "Prod"), (Some(groups[0].id), "DB")]);
    assert_eq!(get(&vault, report.created[0].1).group, Some(groups[1].id));

    let report = commit_defaults(&vault, &batch(vec![grouped("db2", "db2.example", &["Prod", "DB"])]));
    assert_eq!(vault.list_groups().unwrap(), groups);
    assert_eq!(get(&vault, report.created[0].1).group, Some(groups[1].id));
}

#[test]
fn a_target_group_takes_every_written_record() {
    let (_tmp, vault) = new_vault();
    let web = password_profile(&vault, "web", "web.example");
    let ops = find_or_create_group(&vault.store.conn, None, "Ops").unwrap();

    let records = batch(vec![
        grouped("db", "db.example", &["Prod", "DB"]),
        grouped("web", "web.example", &["Staging"]),
        grouped("cache", "cache.example", &["Cache"]),
    ]);
    let mut choices = defaults(&vault.preview_import(&records).unwrap());
    choices.actions = vec![(0, Action::Create), (1, overwrite(&get(&vault, web.id))), (2, Action::Skip)];
    choices.group = ImportGroup::New("Imported".into());
    let report = vault.commit_import(&records, &choices).unwrap();
    let groups = vault.list_groups().unwrap();
    let summary: Vec<_> = groups.iter().map(|group| (group.parent, group.name.as_str())).collect();
    assert_eq!(summary, [(None, "Ops"), (None, "Imported")]);
    assert_eq!(get(&vault, report.created[0].1).group, Some(groups[1].id));
    assert_eq!(get(&vault, web.id).group, Some(groups[1].id));

    for (name, group, want) in [
        ("db2", ImportGroup::New("Ops".into()), ops),
        ("db3", ImportGroup::Existing(groups[1].id), groups[1].id),
    ] {
        let records = batch(vec![grouped(name, &format!("{name}.example"), &["Prod"])]);
        let mut choices = defaults(&vault.preview_import(&records).unwrap());
        choices.group = group;
        let report = vault.commit_import(&records, &choices).unwrap();
        assert_eq!(vault.list_groups().unwrap(), groups, "{name}");
        assert_eq!(get(&vault, report.created[0].1).group, Some(want), "{name}");
    }
    let none = batch(vec![grouped("db4", "db4.example", &["Prod"])]);
    let mut choices = defaults(&vault.preview_import(&none).unwrap());
    choices.actions = vec![(0, Action::Skip)];
    choices.group = ImportGroup::New("Empty".into());
    vault.commit_import(&none, &choices).unwrap();
    let mut choices = defaults(&vault.preview_import(&none).unwrap());
    choices.group = ImportGroup::Existing(Uuid::from_u128(7));
    let before = snapshot(&vault);
    assert!(vault.commit_import(&none, &choices).is_err());
    assert_eq!(snapshot(&vault), before);
    assert_eq!(vault.list_groups().unwrap(), groups);
}

#[test]
fn rollback_on_failure() {
    let (_tmp, vault) = new_vault();
    let existing = password_profile(&vault, "web", "web.example");
    vault.set_connection_password(existing.id, Some("old")).unwrap();
    let existing = get(&vault, existing.id);
    find_or_create_group(&vault.store.conn, None, "Prod").unwrap();
    vault.generate_ed25519("existing").unwrap();
    vault
        .store
        .conn
        .execute_batch("CREATE TRIGGER boom BEFORE INSERT ON connections WHEN NEW.name = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END;")
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (path, _) = key_file(dir.path(), "id_work", 1, None);
    let records = batch(vec![
        Record {
            password: plain("new"),
            ..record("web", "web.example")
        },
        Record {
            group: vec!["Prod".to_owned(), "DB".to_owned()],
            auth: vec![key(&path, true), AuthSpec::Password],
            password: plain("db"),
            ..record("db", "db.example")
        },
        record("boom", "boom.example"),
    ]);
    let mut choices = defaults(&vault.preview_import(&records).unwrap());
    choices.actions[0].1 = overwrite(&existing);
    let before = snapshot(&vault);
    let error = vault.commit_import(&records, &choices).unwrap_err();
    assert!(
        matches!(&error, ImportFailure::Connection(ConnectionError::Vault(_))) && error.to_string().ends_with(": boom"),
        "{error}"
    );
    assert_eq!(snapshot(&vault), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn imported_connection_connects() {
    let user_key = ed25519_key(7);
    let server = TestServer::start(ServerConfig {
        authorized_keys: vec![user_key.public_key().clone()],
        ..ServerConfig::default()
    })
    .await;
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join(".ssh")).unwrap();
    fs::write(home.path().join(".ssh/id_test"), user_key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    let batch = ssh_import(
        home.path(),
        &format!(
            "Host test\n    HostName 127.0.0.1\n    Port {}\n    User u\n    IdentityFile ~/.ssh/id_test\n    IdentitiesOnly yes\n    PreferredAuthentications publickey\n",
            server.port()
        ),
    );
    let (_data, vault) = new_vault();
    let report = commit_defaults(&vault, &batch);
    let id = report.created[0].1;
    assert!(matches!(get(&vault, id).auth.as_slice(), [AuthRef::Key(_)]));
    let endpoint = Endpoint {
        host: "127.0.0.1".to_owned(),
        port: server.port(),
    };
    assert!(vault.trust_host_key_if_unknown(&endpoint, &server_key()).unwrap());

    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(Prompts::default()),
        Settings::default(),
    );
    let (events, mut received) = unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = events.send(event);
    });
    let channel = manager
        .open_channel(
            id,
            Mode::NonInteractive,
            ChannelOwner::Command(Uuid::nil()),
            None,
            Some("true".to_owned()),
            sink,
        )
        .await
        .unwrap();
    channel.eof().await;
    loop {
        match timeout(Duration::from_secs(5), received.recv()).await.unwrap().unwrap() {
            ChannelEvent::ExitStatus(status) => {
                assert_eq!(status, 0);
                break;
            }
            ChannelEvent::Eof => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    channel.close().await;
}

#[test]
fn overwriting_jump_pauses_target_only_key() {
    use crate::access::{DesktopTier, Scope, Tier};
    let (_tmp, v) = new_vault();
    let hop = v.create_connection(draft("hop", "hop.example", vec![AuthRef::Password])).unwrap();
    let target = v
        .create_connection(ConnectionDraft {
            jump: vec![hop.id],
            ..draft("target", "t.example", vec![AuthRef::Password])
        })
        .unwrap();
    let (key, _) = v
        .create_access_key("target", Tier::Full, DesktopTier::None, Scope::Connections(vec![target.id]), None)
        .unwrap();
    let records = batch(vec![Record {
        auth: vec![AuthSpec::Agent],
        ..record("hop", "hop.example")
    }]);
    v.commit_import(&records, &actions(vec![(0, overwrite(&hop))])).unwrap();
    assert_eq!(get(&v, hop.id).auth, [AuthRef::Agent]);
    assert_eq!(get(&v, target.id), target);
    assert!(v.paused(key.id, target.id));
    assert!(!v.paused(key.id, hop.id));
}
