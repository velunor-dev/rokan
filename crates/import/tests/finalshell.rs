//! Copy the synthetic `fixtures/finalshell/basic` tree to add a link pointing outside `conn/`
//! without storing links in git.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::sync::LazyLock;

use rokan_import::{AuthSpec, Batch, ImportError, Incomplete, Record, SkipReason, Source, Undecryptable, finalshell};
use tempfile::TempDir;

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

static FIXTURE: LazyLock<Batch> = LazyLock::new(|| {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("FinalShell");
    copy_tree(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/finalshell/basic"), &data);
    let outside = tmp.path().join("outside_connect_config.json");
    fs::write(
        &outside,
        r#"{"name": "outside", "host": "10.9.9.9", "user_name": "root", "conection_type": 100, "parent_id": "root", "delete_time": 0}"#,
    )
    .unwrap();
    symlink(&outside, data.join("conn/x_connect_config.json")).unwrap();
    finalshell::import(&data).unwrap()
});

fn record<'a>(batch: &'a Batch, name: &str) -> &'a Record {
    batch.records.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no record {name}"))
}

fn skip_reason(batch: &Batch, name: &str) -> SkipReason {
    batch
        .skipped
        .iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no skipped {name}"))
        .reason
}

#[test]
fn imports_nested_groups() {
    let batch = &*FIXTURE;
    assert_eq!(batch.source, Source::FinalShell);
    let db = record(batch, "db-primary");
    assert_eq!(db.group, ["Prod", "DB"]);
    assert_eq!((db.host.as_str(), db.port, db.user.as_str()), ("10.0.0.1", 22, "root"));
    assert_eq!(db.notes, "primary database");
    assert_eq!(db.auth, [AuthSpec::Password]);
    assert!(db.incomplete.is_empty(), "{:?}", db.incomplete);
    assert!(db.origin.file.ends_with("conn/prod/db/1001_connect_config.json"));
    assert_eq!(db.origin.line, None);
    let mut ignored = db.ignored.clone();
    ignored.sort();
    assert_eq!(
        ignored,
        [
            "access_time",
            "create_time",
            "port_forwarding_list",
            "remote_port_forwarding",
            "secret_key_id",
            "terminal_encoding"
        ]
    );
    let files: Vec<_> = batch.records.iter().map(|r| r.origin.file.clone()).collect();
    let mut sorted = files.clone();
    sorted.sort();
    assert_eq!(files, sorted);
    assert!(batch.records.iter().all(|r| r.name != "backup-copy"));
}

#[test]
fn skips_trash_rdp_and_empty_host() {
    let batch = &*FIXTURE;
    assert_eq!(skip_reason(batch, "in-trashed-folder"), SkipReason::Trashed);
    assert_eq!(skip_reason(batch, "deleted-itself"), SkipReason::Trashed);
    assert_eq!(skip_reason(batch, "windows-desktop"), SkipReason::NotSsh);
    assert_eq!(skip_reason(batch, "empty-host"), SkipReason::NoHost);
    assert_eq!(batch.records.len() + batch.skipped.len(), 12);
}

#[test]
fn password_kept_encrypted_until_reveal() {
    let batch = &*FIXTURE;
    let good = record(batch, "db-primary");
    assert_eq!(good.password.as_ref().unwrap().reveal().as_deref().map(String::as_str), Ok("meatshell-test"));
    let bad = record(batch, "bad-password");
    assert_eq!(bad.password.as_ref().unwrap().reveal(), Err(Undecryptable));
    assert!(bad.incomplete.is_empty(), "{:?}", bad.incomplete);
    assert!(record(batch, "string-port").password.is_none());
}

#[test]
fn key_auth_and_proxy_incomplete() {
    let batch = &*FIXTURE;
    let key = record(batch, "key-auth");
    assert_eq!(key.incomplete, [Incomplete::KeyAuthUnsupported]);
    assert!(key.password.is_none());
    assert!(key.auth.is_empty());
    assert!(key.ignored.is_empty(), "{:?}", key.ignored);
    let proxy = record(batch, "via-proxy");
    assert_eq!(proxy.incomplete, [Incomplete::ProxyUnsupported]);
    assert!(proxy.proxy.is_none());
}

#[test]
fn unknown_route_field_incomplete() {
    let batch = &*FIXTURE;
    let rec = record(batch, "unknown-fields");
    assert_eq!(
        rec.incomplete,
        [Incomplete::UnknownField {
            field: "jump_server_id".to_owned()
        }]
    );
    assert!(rec.ignored.contains(&"tab_color".to_owned()));
    assert!(rec.ignored.contains(&"terminal_encoding".to_owned()));
}

#[test]
fn string_port_and_missing_user() {
    let batch = &*FIXTURE;
    let rec = record(batch, "string-port");
    assert_eq!(rec.port, 2222);
    assert!(rec.incomplete.is_empty(), "{:?}", rec.incomplete);
    let rec = record(batch, "no-user");
    assert_eq!(rec.user, "");
    assert_eq!(rec.incomplete, [Incomplete::MissingUser]);
}

#[test]
fn folder_cycle_is_top_level() {
    let batch = &*FIXTURE;
    assert_eq!(record(batch, "in-cycle").group, ["Loop A"]);
}

#[test]
fn missing_conn_dir() {
    let tmp = TempDir::new().unwrap();
    let empty = tmp.path().join("empty");
    fs::create_dir(&empty).unwrap();
    assert_eq!(finalshell::import(&empty), Err(ImportError::NotFound(empty.join("conn"))));

    let linked = tmp.path().join("linked");
    fs::create_dir_all(tmp.path().join("elsewhere")).unwrap();
    fs::create_dir(&linked).unwrap();
    symlink(tmp.path().join("elsewhere"), linked.join("conn")).unwrap();
    assert_eq!(finalshell::import(&linked), Err(ImportError::Unreadable(linked.join("conn"))));

    let file = tmp.path().join("file");
    fs::create_dir(&file).unwrap();
    fs::write(file.join("conn"), "").unwrap();
    assert_eq!(finalshell::import(&file), Err(ImportError::Unreadable(file.join("conn"))));
}

#[test]
fn symlinks_skipped() {
    let batch = &*FIXTURE;
    assert!(
        batch
            .records
            .iter()
            .all(|r| r.name != "outside" && !r.origin.file.ends_with("x_connect_config.json"))
    );
    assert!(batch.skipped.iter().all(|s| s.name != "outside"));
}

#[test]
fn invalid_files_skipped_as_invalid_row() {
    let tmp = TempDir::new().unwrap();
    let conn = tmp.path().join("conn");
    fs::create_dir(&conn).unwrap();
    fs::write(conn.join("a_connect_config.json"), "[1, 2]").unwrap();
    fs::write(conn.join("b_connect_config.json"), b"{\"name\": \"\xff\"}").unwrap();
    fs::write(conn.join("c_connect_config.json"), vec![b' '; (1 << 20) + 1]).unwrap();
    fs::write(conn.join("folder.json"), "nope").unwrap();
    let batch = finalshell::import(tmp.path()).unwrap();
    assert!(batch.records.is_empty());
    let skipped: Vec<_> = batch
        .skipped
        .iter()
        .map(|s| (s.origin.file.file_name().unwrap().to_owned(), s.reason))
        .collect();
    assert_eq!(
        skipped,
        [
            ("a_connect_config.json".into(), SkipReason::InvalidRow),
            ("b_connect_config.json".into(), SkipReason::InvalidRow),
            ("c_connect_config.json".into(), SkipReason::InvalidRow),
        ]
    );
}

#[test]
fn cleans_names_and_rejects_bad_host_and_user() {
    let tmp = TempDir::new().unwrap();
    let conn = tmp.path().join("conn");
    fs::create_dir(&conn).unwrap();
    fs::write(
        conn.join("folder.json"),
        r#"{"id": "f1", "name": "Te\nam", "parent_id": "root", "delete_time": 0}"#,
    )
    .unwrap();
    fs::write(
        conn.join("a_connect_config.json"),
        r#"{"name": "we\u0007b", "host": "10.0.0.1", "port": 70000, "user_name": "ro\u0000ot", "parent_id": "f1"}"#,
    )
    .unwrap();
    fs::write(conn.join("b_connect_config.json"), r#"{"name": "", "host": "bad host", "user_name": "root"}"#).unwrap();
    fs::write(conn.join("c_connect_config.json"), r#"{"host": "10.0.0.3", "user_name": "root", "port": 0}"#).unwrap();
    let batch = finalshell::import(tmp.path()).unwrap();
    let rec = &batch.records[0];
    assert_eq!((rec.name.as_str(), rec.group.as_slice()), ("we b", ["Te am".to_owned()].as_slice()));
    assert_eq!((rec.port, rec.user.as_str()), (22, ""));
    assert_eq!(
        rec.incomplete,
        [
            Incomplete::InvalidValue { field: "port".to_owned() },
            Incomplete::InvalidValue { field: "user".to_owned() },
            Incomplete::MissingUser,
        ]
    );
    assert_eq!((batch.skipped[0].name.as_str(), batch.skipped[0].reason), ("", SkipReason::InvalidHost));
    assert_eq!((batch.records[1].name.as_str(), batch.records[1].port), ("10.0.0.3", 22));
}

fn write_conn(files: &[(impl AsRef<Path>, impl AsRef<[u8]>)]) -> (TempDir, Batch) {
    let tmp = TempDir::new().unwrap();
    let conn = tmp.path().join("conn");
    fs::create_dir(&conn).unwrap();
    for (name, content) in files {
        let path = conn.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let batch = finalshell::import(tmp.path()).unwrap();
    (tmp, batch)
}

fn folder(id: &str, parent: &str, delete_time: u64) -> String {
    format!(r#"{{"id": "{id}", "name": "{id}", "parent_id": "{parent}", "delete_time": {delete_time}}}"#)
}

fn conn_in(name: &str, parent: &str) -> String {
    format!(r#"{{"name": "{name}", "host": "10.0.0.1", "user_name": "root", "parent_id": "{parent}", "delete_time": 0}}"#)
}

#[test]
fn trashed_folder_on_cycle_trashes_connections() {
    let (_tmp, batch) = write_conn(&[
        ("a/folder.json", folder("A", "B", 0)),
        ("b/folder.json", folder("B", "A", 1795688478380)),
        ("a_connect_config.json", conn_in("under-a", "A")),
        ("b_connect_config.json", conn_in("under-b", "B")),
    ]);
    assert!(batch.records.is_empty(), "{:?}", batch.records);
    assert_eq!(skip_reason(&batch, "under-a"), SkipReason::Trashed);
    assert_eq!(skip_reason(&batch, "under-b"), SkipReason::Trashed);
}

#[test]
fn explicit_null_is_not_missing() {
    let (_tmp, batch) = write_conn(&[
        (
            "a_connect_config.json",
            r#"{"name": "null-type", "host": "10.0.0.1", "user_name": "root", "conection_type": null}"#.to_owned(),
        ),
        (
            "b_connect_config.json",
            r#"{"name": "null-port", "host": "10.0.0.2", "user_name": "root", "port": null}"#.to_owned(),
        ),
    ]);
    assert_eq!(skip_reason(&batch, "null-type"), SkipReason::NotSsh);
    let rec = record(&batch, "null-port");
    assert_eq!(rec.port, 22);
    assert_eq!(rec.incomplete, [Incomplete::InvalidValue { field: "port".to_owned() }]);
}

#[test]
fn group_path_capped_at_32_levels() {
    let chain = |top_delete_time| {
        let mut files: Vec<(String, String)> = (0..40)
            .map(|level| {
                let parent = if level == 0 { "root".to_owned() } else { format!("f{}", level - 1) };
                let delete_time = if level == 0 { top_delete_time } else { 0 };
                (format!("{level}/folder.json"), folder(&format!("f{level}"), &parent, delete_time))
            })
            .collect();
        files.push(("deep_connect_config.json".to_owned(), conn_in("deep", "f39")));
        files
    };
    let (_tmp, batch) = write_conn(&chain(0));
    let expected: Vec<String> = (8..40).map(|level| format!("f{level}")).collect();
    assert_eq!(record(&batch, "deep").group, expected);

    let (_tmp, batch) = write_conn(&chain(1795688478380));
    assert!(batch.records.is_empty());
    assert_eq!(skip_reason(&batch, "deep"), SkipReason::Trashed);
}

#[test]
fn any_proxy_value_but_none_is_unsupported() {
    let with_proxy = |name: &str, proxy: &str| {
        (
            format!("{name}_connect_config.json"),
            format!(r#"{{"name": "{name}", "host": "10.0.0.1", "user_name": "root", "proxy_id": {proxy}}}"#),
        )
    };
    let mut files = vec![(
        "absent_connect_config.json".to_owned(),
        r#"{"name": "absent", "host": "10.0.0.1", "user_name": "root"}"#.to_owned(),
    )];
    let direct = [("null", "null"), ("empty", r#""""#), ("zero", "0"), ("zero-text", r#""0""#)];
    let proxied = [
        ("number", "7"),
        ("bool", "true"),
        ("object", r#"{"id": 1}"#),
        ("array", "[1]"),
        ("text", r#""p1""#),
    ];
    files.extend(direct.iter().chain(&proxied).map(|&(name, proxy)| with_proxy(name, proxy)));
    let (_tmp, batch) = write_conn(&files);
    for name in ["absent"].into_iter().chain(direct.map(|(name, _)| name)) {
        assert!(record(&batch, name).incomplete.is_empty(), "{name}");
    }
    for (name, _) in proxied {
        assert_eq!(record(&batch, name).incomplete, [Incomplete::ProxyUnsupported], "{name}");
    }
}

#[test]
fn unnamed_folder_dropped_from_group_path() {
    let (_tmp, batch) = write_conn(&[
        ("t/folder.json", folder("Top", "root", 0)),
        ("u/folder.json", r#"{"id": "u", "parent_id": "Top", "delete_time": 0}"#.to_owned()),
        ("e/folder.json", r#"{"id": "e", "name": "", "parent_id": "u", "delete_time": 0}"#.to_owned()),
        ("n/folder.json", r#"{"id": "n", "name": 5, "parent_id": "e", "delete_time": 0}"#.to_owned()),
        ("x/folder.json", r#"{"id": "x", "parent_id": "root", "delete_time": 1795688478380}"#.to_owned()),
        ("y/folder.json", folder("Y", "x", 0)),
        ("a_connect_config.json", conn_in("deep", "n")),
        ("b_connect_config.json", conn_in("trashed", "Y")),
    ]);
    assert_eq!(record(&batch, "deep").group, ["Top"]);
    assert_eq!(skip_reason(&batch, "trashed"), SkipReason::Trashed);
}
