//! A private nginx tree and executable path allow recovery tests without a live service.
//! Interrupt the commit callback to leave exactly the journal a restart would see.

use super::*;
use crate::manage::sites::apply::{self, Edit, Kind, apply};
use rokan_collect::sites::*;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub(super) fn host() -> Fixture {
    let f = Fixture::new();
    let root = f.server.manager.etc.join("nginx");
    fs::create_dir_all(root.join("conf.d")).unwrap();
    fs::write(root.join("nginx.conf"), "http { include conf.d/*.conf; }").unwrap();
    fake(
        &f.dir,
        "nginx",
        r#"
case "$*" in
-v) echo 'nginx version: nginx/1.24.0' >&2 ;;
-t)
  cd "$PATH/etc/nginx" || exit 1
  if [ -e "$PATH/delay" ] && [ -e rokan/pending.json ]; then
    : > "$PATH/writing"
    /bin/sleep 0.2
  fi
  if [ -e "$PATH/bad" ] || [ -e conf.d/bad.conf ] || { [ -e "$PATH/reject" ] && [ -e rokan/pending.json ]; }; then
    echo "nginx: configuration file $PWD/nginx.conf test failed" >&2
    exit 1
  fi
  echo "nginx: configuration file $PWD/nginx.conf test is successful" >&2 ;;
*) exit 1 ;;
esac"#,
    );
    fake(
        &f.dir,
        "systemctl",
        r#"
echo "$*" >> "$PATH/args"
case "$*" in
"cat nginx") exit 0 ;;
"is-active nginx") if [ -e "$PATH/stopped" ]; then echo inactive; exit 3; fi; echo active ;;
"reload nginx") [ ! -e "$PATH/fail" ] ;;
*) exit 1 ;;
esac"#,
    );
    fake(&f.dir, "ss", r#"[ "$*" = "-H -ltnp" ] && /bin/cat "$PATH/listeners""#);
    fs::write(f.dir.path().join("listeners"), "LISTEN 0 128 *:80 *:* users:((\"nginx\",pid=1,fd=2))\n").unwrap();
    f
}

impl Fixture {
    pub(super) fn request(&self, req: ManageRequest) -> Vec<u8> {
        let r = req.encode().unwrap();
        self.ask(r.name(), std::str::from_utf8(&r.body()).unwrap())
    }

    pub(super) fn root(&self) -> PathBuf {
        self.server.manager.etc.join("nginx")
    }

    fn main_file(&self) -> PathBuf {
        self.root().join("nginx.conf").canonicalize().unwrap()
    }

    fn read_site(&self, path: &Path) -> Result<SiteFile, ManageError> {
        let body = self.request(ManageRequest::SiteFileRead {
            path: path.display().to_string(),
        });
        match ManageReply::decode(&body).unwrap() {
            ManageReply::Data { data, .. } => Ok(data),
            ManageReply::Error(e) => Err(e),
        }
    }
}

fn edit(path: PathBuf, exclusive: bool) -> Edit {
    Edit::Write {
        path,
        content: b"http {}".to_vec(),
        mode: 0o600,
        owner: None,
        exclusive,
    }
}

#[test]
fn validation_rolls_back_edits_and_exclusive_creation() {
    let f = host();
    let m = &f.server.manager;
    let path = f.main_file();
    let before = fs::read(&path).unwrap();
    let bad = f.root().join("conf.d/bad.conf");
    let result = apply(m, Kind::Form, vec![edit(path.clone(), false), edit(bad.clone(), true)], &[], || Ok(()));
    assert!(matches!(result, Err(ManageError::Rejected { .. })));
    assert!(!bad.exists() && !apply::pending(m));
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(matches!(
        apply(m, Kind::Form, vec![edit(path.clone(), true)], &[], || Ok(())),
        Err(ManageError::Failed { .. })
    ));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn broken_config_only_accepts_text() {
    let f = host();
    fs::write(f.dir.path().join("bad"), "").unwrap();
    let run = |kind| apply(&f.server.manager, kind, vec![edit(f.main_file(), false)], &[], || Ok(()));
    assert!(matches!(run(Kind::Form), Err(ManageError::Broken { .. })));
    assert!(!f.root().join("rokan").exists());
    assert!(matches!(run(Kind::Text), Ok(ApplyOutcome::SavedInvalid { .. })));
    assert_eq!(fs::read(f.main_file()).unwrap(), b"http {}");
    assert!(!f.args().contains("reload"));
}

#[test]
fn reload_and_port_failures_restore_and_reload_again() {
    for failed in [true, false] {
        let f = host();
        if failed {
            fs::write(f.dir.path().join("fail"), "").unwrap();
        }
        let before = fs::read(f.main_file()).unwrap();
        let result = apply(&f.server.manager, Kind::Form, vec![edit(f.main_file(), false)], &[81], || Ok(()));
        if failed {
            assert!(matches!(result, Err(ManageError::RevertFailed { .. })));
            assert!(apply::pending(&f.server.manager));
        } else {
            assert!(matches!(result, Err(ManageError::ReloadFailed { .. })));
        }
        assert_eq!(fs::read(f.main_file()).unwrap(), before);
        assert_eq!(f.args().matches("reload nginx").count(), 2);
    }
}

#[test]
fn commit_error_and_stopped_service() {
    let f = host();
    let before = fs::read(f.main_file()).unwrap();
    let m = &f.server.manager;
    assert_eq!(
        apply(m, Kind::Form, vec![edit(f.main_file(), false)], &[80], || Err(ManageError::Conflict)),
        Err(ManageError::Conflict)
    );
    assert_eq!(fs::read(f.main_file()).unwrap(), before);
    assert_eq!(f.args().matches("reload nginx").count(), 2);
    fs::write(f.dir.path().join("stopped"), "").unwrap();
    assert_eq!(
        apply(m, Kind::Form, vec![edit(f.main_file(), false)], &[81], || Ok(())),
        Ok(ApplyOutcome::NotRunning)
    );
    assert_eq!(fs::read(f.main_file()).unwrap(), b"http {}");
    assert_eq!(f.args().matches("reload nginx").count(), 2);
}

fn interrupted(f: &Fixture) -> Manager {
    let mut m = f.server.manager.clone();
    m.nginx_write = Arc::default();
    let path = f.main_file();
    let result = std::panic::catch_unwind(|| {
        let _ = apply(&m, Kind::Form, vec![edit(path, false)], &[], || panic!("interrupted"));
    });
    assert!(result.is_err() && apply::pending(&m));
    assert_eq!(fs::read(f.main_file()).unwrap(), b"http {}");
    f.server.manager.clone()
}

#[test]
fn startup_recovery_and_retry_never_overwrite_third_party_edits() {
    let f = host();
    let before = fs::read(f.main_file()).unwrap();
    let m = interrupted(&f);
    let mut line = String::new();
    f.stream("agent.upgrade", "{}").read_line(&mut line).unwrap();
    assert_eq!(line, "error busy\n");
    drop(m.nginx_write.lock().unwrap()); // The reply is sent before the lock is released.
    apply::recover(&m);
    assert_eq!(fs::read(f.main_file()).unwrap(), before);
    assert!(matches!(apply::state(&m), Pending::Restored { .. }));
    let m = interrupted(&f);
    fs::write(f.main_file(), "external").unwrap();
    assert!(matches!(apply::retry(&m), Err(ManageError::RevertFailed { .. })));
    assert_eq!(fs::read(f.main_file()).unwrap(), b"external");
    assert!(apply::pending(&m));
    assert_eq!(apply(&m, Kind::Text, vec![], &[], || Ok(())), Err(ManageError::Busy));
    fs::write(f.main_file(), "http {}").unwrap();
    apply::retry(&m).unwrap();
    assert_eq!(fs::read(f.main_file()).unwrap(), before);
    assert!(!apply::pending(&m));
}

#[test]
fn files_require_included_private_regular_utf8_paths() {
    let f = host();
    let root = f.root();
    let unused = root.join("unused");
    fs::write(&unused, "").unwrap();
    let outside = f.dir.path().join("outside");
    fs::write(&outside, "").unwrap();
    symlink(&outside, root.join("conf.d/out.conf")).unwrap();
    fs::hard_link(&unused, root.join("conf.d/hard.conf")).unwrap();
    let generated = root.join("conf.d/rokan-web.conf");
    fs::write(&generated, "server {}").unwrap();
    fs::create_dir_all(root.join("rokan/sites")).unwrap();
    fs::write(root.join("rokan/sites/web.json"), "{}").unwrap();
    for path in [unused, outside, root.join("conf.d/hard.conf"), generated] {
        assert_eq!(f.read_site(&path.canonicalize().unwrap()), Err(ManageError::NotFound));
    }
    for content in [vec![0xff], vec![b' '; 256 * 1024 + 1]] {
        fs::write(f.main_file(), content).unwrap();
        assert_eq!(f.read_site(&f.main_file()), Err(ManageError::Invalid));
    }
}

fn save(file: &SiteFile, change: FileChange) -> ManageRequest {
    ManageRequest::SiteFileWrite {
        path: file.path.clone(),
        digest: file.digest.clone(),
        change,
    }
}

#[test]
fn text_history_digest_permissions_and_symlink() {
    let f = host();
    let path = f.root().join("available");
    let link = f.root().join("conf.d/site.conf");
    symlink(&path, &link).unwrap();
    let original = "server {\r\n server_name test;\r\n}\r\n";
    fs::write(&path, original).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let meta = path.metadata().unwrap();
    let path = path.canonicalize().unwrap();
    let read = || f.read_site(&path).unwrap();
    let first = read();
    assert_eq!(first.sites, ["test"]);
    assert_eq!(first.content, original);
    let write = |change| {
        let body = f.request(save(&read(), change));
        assert!(matches!(ManageReply::<SiteApplied>::decode(&body), Ok(ManageReply::Data { .. })));
    };
    write(FileChange::Save { content: original.into() });
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
    for i in 1..=5 {
        write(FileChange::Save { content: format!("# {i}") });
    }
    assert_eq!(
        error(&f.request(save(&first, FileChange::Save { content: String::new() }))),
        ManageError::Conflict
    );
    let backups = read().backups;
    assert_eq!(backups.len(), 5);
    write(FileChange::Restore { backup: backups[0].id.clone() });
    assert_eq!(read().content, "# 4");
    assert!(link.is_symlink());
    let after = path.metadata().unwrap();
    assert_eq!((after.mode(), after.uid(), after.gid()), (meta.mode(), meta.uid(), meta.gid()));
}

#[test]
fn disconnect_during_validation_still_commits() {
    let f = host();
    fs::write(f.dir.path().join("delay"), "").unwrap();
    let file = f.read_site(&f.main_file()).unwrap();
    let req = save(
        &file,
        FileChange::Save {
            content: "http {server {server_name after;}}".into(),
        },
    )
    .encode()
    .unwrap();
    let stream = f.stream(req.name(), std::str::from_utf8(&req.body()).unwrap());
    let deadline = Instant::now() + Duration::from_secs(4);
    while !f.dir.path().join("writing").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(stream);
    while apply::pending(&f.server.manager) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let ManageReply::Data { data, .. } = ManageReply::<SiteOverview>::decode(&f.ask("manage.site_list", "")).unwrap() else {
        panic!()
    };
    assert_eq!(data.sites[0].domains, ["after"]);
    assert_eq!(f.read_site(&f.main_file()).unwrap().backups.len(), 1);
}

#[test]
fn rejected_is_not_recovery_and_failed_rollback_reload_is_retryable() {
    let f = host();
    let m = &f.server.manager;
    fs::write(f.dir.path().join("reject"), "").unwrap();
    assert!(matches!(
        apply(m, Kind::Form, vec![edit(f.main_file(), false)], &[], || Ok(())),
        Err(ManageError::Rejected { .. })
    ));
    assert_eq!(apply::state(m), Pending::None);
    fs::remove_file(f.dir.path().join("reject")).unwrap();
    let failed = f.dir.path().join("fail");
    let result = apply(m, Kind::Form, vec![edit(f.main_file(), false)], &[], || {
        fs::write(&failed, "").unwrap();
        Err(ManageError::Conflict)
    });
    assert!(matches!(result, Err(ManageError::RevertFailed { .. })));
    assert!(apply::pending(m));
    assert!(apply::retry(m).is_err());
    fs::remove_file(failed).unwrap();
    apply::retry(m).unwrap();
    assert!(!apply::pending(m));
    assert_eq!(apply::state(m), Pending::None);
}

#[test]
fn manual_listener_must_be_acquired() {
    let f = host();
    let file = f.read_site(&f.main_file()).unwrap();
    let req = save(
        &file,
        FileChange::Save {
            content: "http {server {listen 8081;}}".into(),
        },
    )
    .encode()
    .unwrap();
    let mut stream = f.stream(req.name(), std::str::from_utf8(&req.body()).unwrap());
    stream.get_ref().set_read_timeout(Some(Duration::from_secs(12))).unwrap();
    let reply = frame(&mut stream);
    assert!(matches!(
        ManageReply::<SiteApplied>::decode(&reply),
        Ok(ManageReply::Error(ManageError::ReloadFailed { .. }))
    ));
}

#[test]
fn unnamed_blocks_count_towards_file_impact() {
    let f = host();
    fs::write(f.main_file(), "http {server {} server {server_name example;}}").unwrap();
    let file = f.read_site(&f.main_file()).unwrap();
    assert_eq!(file.sites, [format!("{}:1", file.path), "example".into()]);
}

#[test]
fn recovery_refuses_linked_backup_tree() {
    let f = host();
    let m = interrupted(&f);
    let dir = f.root().join("rokan/pending");
    let moved = f.dir.path().join("outside");
    fs::rename(&dir, &moved).unwrap();
    symlink(&moved, &dir).unwrap();
    assert!(matches!(apply::retry(&m), Err(ManageError::RevertFailed { .. })));
    assert!(apply::pending(&m) && moved.join("0").is_file());
    assert!(!moved.join("error").exists());
    fs::write(moved.join("error"), "untrusted").unwrap();
    assert!(!matches!(apply::state(&m),Pending::RestoreFailed{message} if message=="untrusted"));
    fs::remove_file(&dir).unwrap();
    fs::rename(moved, dir).unwrap();
    apply::retry(&m).unwrap();
}
