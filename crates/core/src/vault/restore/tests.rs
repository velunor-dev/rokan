use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, params};

use super::*;
use crate::access::DesktopTier;
use crate::datadir::DataDir;
use crate::keystore::{FileKeyStore, MemoryKeyStore};
use crate::testing::{cost, draft, first_version, first_version_slots};
use crate::vault::backup::seal;
use crate::vault::keychain::Unlock;
use crate::vault::open::OpenOutcome;
use crate::vault::password::TEST_PARAMS;
use crate::vault::recovery;

#[derive(Clone, Copy)]
enum Fault {
    Stop,
    Fail,
}

thread_local! {
    static FAULT: Cell<Option<(Step, Fault)>> = const { Cell::new(None) };
}

pub(in crate::vault) fn fault(step: Step) -> Result<(), VaultError> {
    match FAULT.get() {
        Some((at, fault)) if at == step => {
            FAULT.set(None);
            match fault {
                Fault::Stop => resume_unwind(Box::new(step)),
                Fault::Fail => Err(StoreError::Io(io::Error::other("injected failure")).into()),
            }
        }
        _ => Ok(()),
    }
}

fn stop_after<T>(step: Step, run: impl FnOnce() -> T) {
    FAULT.set(Some((step, Fault::Stop)));
    let stopped = catch_unwind(AssertUnwindSafe(run)).is_err();
    FAULT.set(None);
    assert!(stopped, "did not reach {step:?}");
}

#[test]
fn cloud_session_is_local_and_requires_unlock() {
    let a = Side::new();
    let mut v = a.ready();
    let root = root_of(&v);
    let before = v.content_fingerprint(PREFS).unwrap();
    v.save_cloud_session(Some(b"first")).unwrap();
    v.save_cloud_session(Some(b"second")).unwrap();
    assert_eq!(v.cloud_session().unwrap().unwrap().as_slice(), b"second");
    assert_eq!(before, v.content_fingerprint(PREFS).unwrap());
    assert!(!v.current().unwrap().has_data);
    let file = v.export_backup(PREFS).unwrap();
    let b = Side::new();
    let checked = check(&b.path, &file, root, b.ready().current().unwrap()).unwrap();
    let db = Connection::open(&checked.snapshot.path).unwrap();
    assert_eq!(db.query_row("SELECT count(*) FROM secrets", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    drop(db);
    stage(&b.path, &b.item, checked, SETTINGS, None).unwrap();
    assert!(b.start().cloud_session().unwrap().is_none());
    v.save_cloud_session(None).unwrap();
    assert!(v.cloud_session().unwrap().is_none());
    v.save_cloud_session(Some(b"locked")).unwrap();
    v.clear_key();
    assert!(matches!(v.cloud_session(), Err(VaultError::Locked)));
    assert!(matches!(v.save_cloud_session(Some(b"denied")), Err(VaultError::Locked)));
}

const SECRET: &[u8] = b"hunter2";
const PREFS: &[u8] = br#"{"theme":"dark"}"#;
const SETTINGS: &[u8] = br#"{"format":1,"theme":"restored"}"#;

struct Side {
    _tmp: tempfile::TempDir,
    path: PathBuf,
    main: Arc<MemoryKeyStore>,
    item: MemoryKeyStore,
}

impl Side {
    fn stage_current(&self, v: &Vault, file: &[u8]) {
        let checked = check(&self.path, file, root_of(v), v.current().unwrap()).unwrap();
        stage(&self.path, &self.item, checked, SETTINGS, None).unwrap();
    }
    fn stage_fresh(&self, file: &[u8], root: RootKey) {
        let checked = check(&self.path, file, root, self.ready().current().unwrap()).unwrap();
        stage(&self.path, &self.item, checked, SETTINGS, None).unwrap();
    }
    fn new() -> Side {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().to_path_buf();
        Side {
            _tmp: tmp,
            path,
            main: Arc::new(MemoryKeyStore::new()),
            item: MemoryKeyStore::new(),
        }
    }

    fn open(&self) -> OpenOutcome {
        Vault::open(DataDir::open(&self.path).unwrap(), self.main.clone()).unwrap()
    }

    fn ready(&self) -> Vault {
        match self.open() {
            OpenOutcome::Ready(vault) => vault,
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    fn orphaned(&self) -> OrphanedVault {
        match self.open() {
            OpenOutcome::RootMissing(orphan) => orphan,
            other => panic!("expected RootMissing, got {other:?}"),
        }
    }

    fn finish(&self) -> Result<(), VaultError> {
        let dir = DataDir::open(&self.path).unwrap();
        finish(dir.path(), &*self.main, &self.item)
    }

    fn start(&self) -> Vault {
        self.finish().unwrap();
        self.ready()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn orphans(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(&self.path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_str().unwrap().starts_with("rokan.orphaned-"))
            .collect();
        found.sort();
        found
    }

    fn listing(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != CHECK_DIR)
            .collect();
        names.sort();
        names
    }

    fn check_dir_is_empty(&self) -> bool {
        fs::read_dir(self.file(CHECK_DIR)).map_or(true, |mut entries| entries.next().is_none())
    }
}

fn root_of(vault: &Vault) -> RootKey {
    vault.keychain().unlock(Unlock::Stored).unwrap().root().clone()
}

fn names(vault: &Vault) -> Vec<String> {
    vault.list_connections().unwrap().into_iter().map(|c| c.name).collect()
}

fn secret(vault: &Vault) -> Option<Vec<u8>> {
    vault.get_secret("host", "h1", "password").unwrap().map(|s| s.to_vec())
}

fn connections_in(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM connections", [], |row| row.get(0))
        .unwrap()
}

fn source() -> (Side, Vec<u8>, RootKey, Uuid) {
    let a = Side::new();
    let vault = a.ready();
    vault.put_secret("host", "h1", "password", SECRET).unwrap();
    let kept = vault.create_connection(draft("kept", "kept.example")).unwrap();
    vault.record_command("ls").unwrap();
    vault.save_costs(&[(None, cost("kept", &[kept.id]))]).unwrap();
    vault.record_recent_paths(kept.id, &[(true, "/srv".into())]).unwrap();
    let root = root_of(&vault);
    let file = vault.export_backup(PREFS).unwrap();
    let id = vault.vault_id();
    drop(vault);
    (a, file, root, id)
}

fn assert_backup_data(vault: &Vault) {
    assert_eq!(names(vault), ["kept"]);
    assert_eq!(secret(vault).as_deref(), Some(SECRET));
    assert_eq!(vault.list_commands().unwrap()[0].line, "ls");
    let kept = cost("kept", &[vault.list_connections().unwrap()[0].id]);
    assert_eq!(vault.costs().unwrap().into_iter().map(|c| c.entry).collect::<Vec<_>>(), [kept]);
    assert!(vault.list_recent_paths().unwrap().is_empty());
}

struct Scenario {
    _a: Side,
    b: Side,
    file: Vec<u8>,
    root: RootKey,
    vault_id: Uuid,
    main_before: Vec<u8>,
}

fn scenario() -> Scenario {
    let (a, file, root, vault_id) = source();
    let b = Side::new();
    let vault = b.ready();
    vault.create_connection(draft("local", "local.example")).unwrap();
    drop(vault);
    fs::write(b.file(SETTINGS_FILE), b"old").unwrap();
    let main_before = b.main.contents().unwrap();
    let words = recovery::words(&root);
    Scenario {
        _a: a,
        b,
        file,
        root: recovery::parse(words.as_str()).unwrap(),
        vault_id,
        main_before,
    }
}

impl Scenario {
    fn stage(&self) -> Result<(), VaultError> {
        let vault = self.b.ready();
        let mut checked = check(&self.b.path, &self.file, self.root.clone(), vault.current().unwrap()).unwrap();
        checked.record = Some(RestoreRecord {
            device: Some("origin".into()),
            created: checked.header.created,
            at: 0,
            undo: None,
        });
        assert!(!checked.same_root);
        stage(&self.b.path, &self.b.item, checked, SETTINGS, None)
    }

    fn assert_restored(&self) {
        let vault = self.b.start();
        assert_eq!(vault.vault_id(), self.vault_id);
        assert!(!vault.is_locked());
        assert_backup_data(&vault);
        let expected = SlotList::new_direct(self.vault_id, self.root.clone()).encode().unwrap().to_vec();
        assert_eq!(self.b.main.contents(), Some(expected));
        assert_eq!(self.b.item.contents(), None);
        assert_eq!(fs::read(self.b.file(SETTINGS_FILE)).unwrap(), SETTINGS);
        assert!(!self.b.file(STAGE_DIR).exists());
        assert!(!self.b.orphans().is_empty());
    }

    fn assert_original(&self) {
        let vault = self.b.start();
        assert_eq!(names(&vault), ["local"]);
        assert_eq!(self.b.main.contents().as_ref(), Some(&self.main_before));
        assert_eq!(self.b.item.contents(), None);
        assert_eq!(fs::read(self.b.file(SETTINGS_FILE)).unwrap(), b"old");
        assert!(!self.b.file(STAGE_DIR).exists());
        assert!(self.b.orphans().is_empty());
    }
}

struct FailsReadBack<'a> {
    inner: &'a MemoryKeyStore,
    armed: AtomicBool,
}

impl KeyStore for FailsReadBack<'_> {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            return Err(KeyStoreError::Unavailable("gone".into()));
        }
        self.inner.load()
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.inner.create(bytes)?;
        self.armed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.inner.replace(expected, bytes)?;
        self.armed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.inner.delete()
    }
}

fn hostile(edit: impl FnOnce(&Path)) -> (Side, Vec<u8>, RootKey) {
    let a = Side::new();
    let vault = a.ready();
    vault.generate_ed25519("test").unwrap();
    for i in 0..300 {
        vault.store.put_secret("host", &format!("h{i}"), "password", &[7; 200]).unwrap();
    }
    let root = root_of(&vault);
    let snapshot = snapshot(&a.path, &vault.store).unwrap();
    let path = a.path.join("hostile.sqlite");
    fs::write(&path, &*snapshot).unwrap();
    edit(&path);
    let header = Header {
        vault_id: vault.vault_id(),
        root_key_id: vault.root_key_id(),
        created: 0,
    };
    let file = seal(&derive_key(&root, &Purpose::Backup), &header, b"{}", &fs::read(&path).unwrap()).unwrap();
    fs::remove_file(&path).unwrap();
    drop(vault);
    (a, file, root)
}

type Edit<'a> = &'a dyn Fn(&Path);

fn sql(statement: &'static str) -> impl Fn(&Path) {
    move |path| Connection::open(path).unwrap().execute_batch(statement).unwrap()
}

#[test]
fn same_root_check_and_restore_preserve_live_data_until_restart() {
    let (a, file, root, id) = source();
    let vault = a.ready();
    let checked = check(&a.path, &file, root, vault.current().unwrap()).unwrap();
    assert!(checked.same_root && checked.current_has_data);
    assert_eq!(checked.header.vault_id, id);
    assert_eq!(checked.prefs.as_slice(), PREFS);
    let debug = format!("{checked:?}");
    assert!(!debug.contains("dark") && !debug.contains("prefs") && !debug.contains("RootKey"), "{debug}");
    drop(checked);
    assert!(a.check_dir_is_empty());
    vault.put_secret("host", "h1", "password", b"changed").unwrap();
    vault.create_connection(draft("added", "added.example")).unwrap();
    let main_before = a.main.contents();
    let read = || [DB_FILE, "rokan.sqlite-wal"].map(|name| fs::read(a.file(name)).unwrap());
    let db_before = read();
    let checked = check(&a.path, &file, root_of(&vault), vault.current().unwrap()).unwrap();
    stage(&a.path, &a.item, checked, SETTINGS, None).unwrap();
    assert_eq!(read(), db_before);
    assert_eq!(a.main.contents(), main_before);
    assert_eq!(a.item.contents(), None);
    assert!(a.file(STAGE_DIR).join(MARKER).exists());
    assert!(matches!(
        stage(
            &a.path,
            &a.item,
            check(&a.path, &file, root_of(&vault), vault.current().unwrap()).unwrap(),
            SETTINGS,
            None
        ),
        Err(VaultError::Store(StoreError::Io(_)))
    ));
    assert!(a.file(STAGE_DIR).join(MARKER).exists());
    drop(vault);
    let vault = a.start();
    assert_backup_data(&vault);
    assert_eq!(a.main.contents(), main_before);
    let orphans = a.orphans();
    assert_eq!(orphans.len(), 1);
    assert_eq!(connections_in(&orphans[0]), 2);
}

#[test]
fn words_check_on_fresh_and_populated_vaults_is_read_only() {
    let (_a, file, root, id) = source();
    let b = Side::new();
    let vault = b.ready();
    let own = root_of(&vault);
    assert!(matches!(
        check(&b.path, &file, own, vault.current().unwrap()),
        Err(VaultError::Backup(BackupError::OtherRoot))
    ));
    let words = recovery::words(&root);
    let checked = check(&b.path, &file, recovery::parse(words.as_str()).unwrap(), vault.current().unwrap()).unwrap();
    assert!(!checked.same_root && !checked.current_has_data);
    assert_eq!(checked.header.vault_id, id);
    drop(checked);
    vault.create_connection(draft("local", "local.example")).unwrap();
    let read = || [DB_FILE, "rokan.sqlite-wal"].map(|name| fs::read(b.file(name)).unwrap());
    let (listing, bytes, item) = (b.listing(), read(), b.main.contents());
    let words = recovery::words(&root);
    let checked = check(&b.path, &file, recovery::parse(words.as_str()).unwrap(), vault.current().unwrap()).unwrap();
    assert_eq!(fs::read_dir(b.file(CHECK_DIR)).unwrap().count(), 1);
    assert_eq!((b.listing(), read(), b.main.contents()), (listing.clone(), bytes.clone(), item.clone()));
    assert_eq!(b.item.contents(), None);
    drop(checked);
    assert!(b.check_dir_is_empty());
    assert_eq!((b.listing(), read(), b.main.contents()), (listing, bytes, item));
}

#[test]
fn other_vault_with_the_same_root_is_refused() {
    let (_a, file, root, _) = source();
    let c = Side::new();
    c.main
        .create(&SlotList::new_direct(Uuid::from_u128(99), root.clone()).encode().unwrap())
        .unwrap();
    let vault = c.ready();
    assert!(matches!(
        check(&c.path, &file, root, vault.current().unwrap()),
        Err(VaultError::Backup(BackupError::OtherVault))
    ));
    assert!(c.check_dir_is_empty());
}

#[tokio::test]
async fn completed_root_change_invalidates_current_and_checked() {
    use crate::ssh::manager_tests::Prompts;
    use crate::ssh::{ConnectionManager, Settings};

    let side = Side::new();
    let vault = side.ready();
    let kc = vault.keychain();
    let unlocked = kc.unlock(Unlock::Stored).unwrap();
    let root = unlocked.root();
    let file = vault.export_backup(PREFS).unwrap();
    let current = vault.current().unwrap();
    let checked = check(&side.path, &file, root.clone(), current.clone()).unwrap();
    let new = RootKey::generate().unwrap();
    let manager = ConnectionManager::new(
        Arc::new(std::sync::Mutex::new(vault)),
        tokio::runtime::Handle::current(),
        side.path.clone(),
        Arc::new(Prompts::default()),
        Settings::default(),
    );
    manager.change_root(&unlocked, &new, None).unwrap();
    let stale_current = check(&side.path, &file, root.clone(), current);
    let stale_checked = stage(&side.path, &side.item, checked, SETTINGS, None);
    assert_eq!(
        (
            matches!(stale_current, Err(VaultError::Mismatch)),
            matches!(stale_checked, Err(VaultError::Mismatch))
        ),
        (true, true)
    );
    assert!(!side.file(STAGE_DIR).exists());
}

#[test]
fn a_hostile_snapshot_is_refused() {
    let corrupt_last_page = |path: &Path| {
        let mut bytes = fs::read(path).unwrap();
        let at = bytes.len() - 4096;
        bytes[at..at + 16].fill(0x00);
        fs::write(path, bytes).unwrap();
    };
    let garbage = |path: &Path| fs::write(path, b"garbage").unwrap();
    let cases: [(&str, Edit); 10] = [
        ("invalid key id", &sql("UPDATE keys SET id = 'invalid';")),
        ("trigger", &sql("CREATE TRIGGER t AFTER INSERT ON keys BEGIN DELETE FROM secrets; END;")),
        ("view", &sql("CREATE VIEW v AS SELECT 1;")),
        ("unknown table", &sql("CREATE TABLE extra (v);")),
        ("extra column", &sql("ALTER TABLE keys ADD COLUMN x;")),
        ("extra index", &sql("CREATE INDEX i ON keys (name);")),
        ("missing table", &sql("DROP TABLE forwards;")),
        ("integrity", &corrupt_last_page),
        (
            "meta",
            &sql("UPDATE meta SET value = x'00000000000000000000000000000001' WHERE key = 'vault_id';"),
        ),
        ("not a database", &garbage),
    ];
    for (name, edit) in cases {
        let (a, file, root) = hostile(edit);
        let vault = a.ready();
        let result = check(&a.path, &file, root, vault.current().unwrap());
        assert!(matches!(result, Err(VaultError::Backup(BackupError::Unsafe))), "{name}: {result:?}");
        assert!(a.check_dir_is_empty(), "{name}");
        assert!(!a.file(STAGE_DIR).exists(), "{name}");
    }
    let (a, file, root) = hostile(|_| {});
    let vault = a.ready();
    check(&a.path, &file, root, vault.current().unwrap()).unwrap();
}

#[test]
fn same_root_with_a_password_reopens_locked() {
    let (a, file, root, _) = source();
    let vault = a.ready();
    let keychain = vault.keychain();
    keychain.protect(&keychain.unlock(Unlock::Stored).unwrap(), Some((b"pw", TEST_PARAMS))).unwrap();
    let main_before = a.main.contents();
    stage(&a.path, &a.item, check(&a.path, &file, root, vault.current().unwrap()).unwrap(), SETTINGS, None).unwrap();
    drop(vault);
    let mut vault = a.start();
    assert!(vault.is_locked());
    assert_eq!(a.main.contents(), main_before);
    let unlocked = vault.keychain().unlock(Unlock::Password(b"pw")).unwrap();
    vault.set_key(unlocked.root()).unwrap();
    assert_backup_data(&vault);
}

#[test]
fn restore_from_root_missing() {
    let (a, file, root, id) = source();
    a.main.delete().unwrap();
    let orphan = a.orphaned();
    let words = recovery::words(&root);
    let checked = check(&a.path, &file, recovery::parse(words.as_str()).unwrap(), orphan.current().unwrap()).unwrap();
    assert!(checked.same_root && checked.current_has_data);
    stage(&a.path, &a.item, checked, SETTINGS, None).unwrap();
    assert_eq!(a.main.contents(), None);
    drop(orphan);
    let vault = a.start();
    assert_backup_data(&vault);
    assert_eq!(a.main.contents(), Some(SlotList::new_direct(id, root).encode().unwrap().to_vec()));
    assert_eq!(a.item.contents(), None);
}

#[test]
fn restore_replaces_settings_and_archives_late_wal_writes() {
    let (a, file, root, _) = source();
    fs::write(a.file(SETTINGS_FILE), b"old").unwrap();
    let vault = a.ready();
    stage(&a.path, &a.item, check(&a.path, &file, root, vault.current().unwrap()).unwrap(), b"new", None).unwrap();
    assert_eq!(fs::read(a.file(SETTINGS_FILE)).unwrap(), b"old");

    vault.create_connection(draft("late", "late.example")).unwrap();
    let crashed = [DB_FILE, "rokan.sqlite-wal"].map(|name| fs::read(a.file(name)).unwrap());
    drop(vault);
    fs::write(a.file(DB_FILE), &crashed[0]).unwrap();
    fs::write(a.file("rokan.sqlite-wal"), &crashed[1]).unwrap();
    let _ = fs::remove_file(a.file("rokan.sqlite-shm"));
    assert_backup_data(&a.start());
    assert_eq!(fs::read(a.file(SETTINGS_FILE)).unwrap(), b"new");
    let orphans = a.orphans();
    assert_eq!(orphans.len(), 1);
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = orphans[0].clone().into_os_string();
        sidecar.push(suffix);
        assert!(!Path::new(&sidecar).exists(), "{suffix}");
    }
    assert_eq!(connections_in(&orphans[0]), 2);
}

#[test]
fn cancel_clears_staging_and_allows_a_clean_retry() {
    let sc = scenario();
    sc.stage().unwrap();
    cancel(&sc.b.path, &sc.b.item).unwrap();
    assert!(!sc.b.file(STAGE_DIR).exists());
    assert_eq!(sc.b.item.contents(), None);
    sc.assert_original();

    sc.stage().unwrap();
    assert!(sc.b.item.contents().is_some());
    assert_eq!(sc.b.main.contents().as_ref(), Some(&sc.main_before));
    sc.assert_restored();
    assert_eq!(connections_in(&sc.b.orphans()[0]), 1);
}

#[test]
fn incomplete_staging_is_discarded_on_restart() {
    for step in [Step::StageFiles, Step::StageItem] {
        let sc = scenario();
        stop_after(step, || sc.stage());
        if matches!(step, Step::StageFiles) {
            assert_eq!(sc.b.item.contents(), None);
        } else {
            assert!(sc.b.item.contents().is_some());
            assert!(sc.b.file(STAGE_DIR).join(STAGED_DB).exists());
            assert!(!sc.b.file(STAGE_DIR).join(MARKER).exists());
        }
        sc.assert_original();
    }
}

#[test]
fn stop_after_the_marker() {
    let sc = scenario();
    stop_after(Step::StageMarker, || sc.stage());
    assert!(!sc.b.file(RECORD).exists());
    let pending: RestoreRecord = serde_json::from_slice(&fs::read(sc.b.file(STAGE_DIR).join(RECORD)).unwrap()).unwrap();
    assert_eq!(pending.at, 0);
    sc.assert_restored();
    let done: RestoreRecord = serde_json::from_slice(&fs::read(sc.b.file(RECORD)).unwrap()).unwrap();
    assert!(done.at > 0);
    assert_eq!(done.device, pending.device);
}

#[test]
fn a_stale_restore_item_is_replaced() {
    let sc = scenario();
    sc.b.item.create(b"stale").unwrap();
    sc.stage().unwrap();
    assert_ne!(sc.b.item.contents().as_deref(), Some(&b"stale"[..]));
    sc.assert_restored();
}

#[test]
fn a_failed_stage_step_changes_nothing() {
    for step in [Step::StageFiles, Step::StageItem, Step::StageMarker] {
        let sc = scenario();
        FAULT.set(Some((step, Fault::Fail)));
        assert!(matches!(sc.stage(), Err(VaultError::Store(StoreError::Io(_)))), "{step:?}");
        assert!(!sc.b.file(STAGE_DIR).exists(), "{step:?}");
        assert_eq!(sc.b.item.contents(), None, "{step:?}");
        sc.assert_original();
    }
    let sc = scenario();
    sc.b.item.fail_next_store(KeyStoreError::Unavailable("down".into()));
    assert!(matches!(sc.stage(), Err(VaultError::KeyStoreUnavailable(_))));
    assert!(!sc.b.file(STAGE_DIR).exists());
    sc.assert_original();
}

#[test]
fn interrupted_finish_recovers_at_every_step() {
    for step in [
        Step::ArchiveLinked,
        Step::FinishArchive,
        Step::FinishDb,
        Step::FinishSettings,
        Step::FinishKeychain,
        Step::FinishCleanup,
    ] {
        let sc = scenario();
        sc.stage().unwrap();
        stop_after(step, || sc.b.finish());
        if matches!(step, Step::ArchiveLinked) {
            assert!(sc.b.file(DB_FILE).exists());
        }
        sc.assert_restored();
        if matches!(step, Step::ArchiveLinked) {
            let orphans = sc.b.orphans();
            assert_eq!(orphans.len(), 2);
            assert_eq!(fs::read(&orphans[0]).unwrap(), fs::read(&orphans[1]).unwrap());
            assert_eq!(connections_in(&orphans[0]), 1);
        }
    }
}

#[test]
fn finish_read_back_fails_then_completes_on_the_next_start() {
    let sc = scenario();
    sc.stage().unwrap();
    let main = FailsReadBack {
        inner: &sc.b.main,
        armed: AtomicBool::new(false),
    };
    let dir = DataDir::open(&sc.b.path).unwrap();
    assert!(matches!(finish(dir.path(), &main, &sc.b.item), Err(VaultError::KeyStoreUnconfirmed)));
    drop(dir);
    assert!(sc.b.item.contents().is_some());
    assert!(sc.b.file(STAGE_DIR).join(MARKER).exists());
    sc.assert_restored();
}

#[test]
fn main_item_changed_after_staging_still_completes() {
    let sc = scenario();
    sc.stage().unwrap();
    let other = SlotList::new_direct(Uuid::from_u128(5), RootKey::from_bytes([3; 32])).encode().unwrap();
    sc.b.main.replace(&sc.main_before, &other).unwrap();
    sc.assert_restored();
}

#[test]
fn restore_item_missing_fails_without_a_new_root() {
    let sc = scenario();
    sc.stage().unwrap();
    sc.b.item.delete().unwrap();
    for _ in 0..2 {
        assert!(matches!(sc.b.finish(), Err(VaultError::RestoreItemMissing)));
        assert_eq!(sc.b.main.contents().as_ref(), Some(&sc.main_before));
        assert!(sc.b.file(STAGE_DIR).join(MARKER).exists());
        assert!(sc.b.file(STAGE_DIR).join(STAGED_DB).exists());
        assert!(sc.b.orphans().is_empty());
    }
    assert_eq!(names(&sc.b.ready()), ["local"]);
    assert_eq!(fs::read(sc.b.file(SETTINGS_FILE)).unwrap(), b"old");
}

#[test]
fn keep_needs_the_main_item_to_carry_the_restored_root() {
    let (a, file, root, _) = source();
    let vault = a.ready();
    vault.create_connection(draft("added", "added.example")).unwrap();
    stage(&a.path, &a.item, check(&a.path, &file, root, vault.current().unwrap()).unwrap(), SETTINGS, None).unwrap();
    drop(vault);
    let main = a.main.contents().unwrap();
    let other = SlotList::new_direct(Uuid::from_u128(5), RootKey::from_bytes([3; 32])).encode().unwrap();
    let staged = || [MARKER, STAGED_DB, STAGED_SETTINGS].map(|name| fs::read(a.file(STAGE_DIR).join(name)).unwrap());
    let before = (a.listing(), fs::read(a.file(DB_FILE)).unwrap(), staged());
    for replaced in [false, true] {
        a.main.delete().unwrap();
        if replaced {
            a.main.create(&other).unwrap();
        }
        assert!(matches!(a.finish(), Err(VaultError::RestoreItemMissing)), "{replaced}");
        assert_eq!((a.listing(), fs::read(a.file(DB_FILE)).unwrap(), staged()), before, "{replaced}");
    }
    a.main.delete().unwrap();
    a.main.create(&main).unwrap();
    assert_backup_data(&a.start());
    assert_eq!(a.orphans().len(), 1);
    assert!(!a.file(STAGE_DIR).exists());
}

#[test]
fn a_leftover_check_dir_is_removed_on_start() {
    let a = Side::new();
    a.ready();
    fs::create_dir(a.file(CHECK_DIR)).unwrap();
    fs::write(a.file(CHECK_DIR).join("left.sqlite"), b"x").unwrap();
    a.start();
    assert!(!a.file(CHECK_DIR).exists());
}

fn occupied_names(path: &Path) -> Vec<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    (now..now + 5).map(|t| path.join(format!("rokan.orphaned-{t}.sqlite"))).collect()
}

#[test]
fn archive_never_replaces_an_existing_name() {
    let a = Side::new();
    a.ready();
    let taken = occupied_names(&a.path);
    fs::write(a.file("target"), b"target").unwrap();
    for (i, name) in taken.iter().enumerate() {
        match i % 4 {
            0 => fs::write(name, b"taken").unwrap(),
            1 => fs::create_dir(name).unwrap(),
            #[cfg(unix)]
            2 => std::os::unix::fs::symlink(a.file("target"), name).unwrap(),
            #[cfg(unix)]
            _ => std::os::unix::fs::symlink("missing-target", name).unwrap(),
            #[cfg(not(unix))]
            _ => fs::write(name, b"taken").unwrap(),
        }
    }
    let db = fs::read(a.file(DB_FILE)).unwrap();
    archive(&a.path, &a.file(DB_FILE)).unwrap();
    assert!(!a.file(DB_FILE).exists());
    for (i, name) in taken.iter().enumerate() {
        match i % 4 {
            0 => assert_eq!(fs::read(name).unwrap(), b"taken"),
            1 => assert!(name.is_dir()),
            #[cfg(unix)]
            2 => assert_eq!(fs::read(name).unwrap(), b"target"),
            #[cfg(unix)]
            _ => assert_eq!(fs::read_link(name).unwrap(), Path::new("missing-target")),
            #[cfg(not(unix))]
            _ => assert_eq!(fs::read(name).unwrap(), b"taken"),
        }
    }
    assert_eq!(fs::read(a.file("target")).unwrap(), b"target");
    let archived: Vec<PathBuf> = a.orphans().into_iter().filter(|p| !taken.contains(p)).collect();
    assert_eq!(archived.len(), 1);
    assert!(archived[0].to_str().unwrap().ends_with("-1.sqlite"));
    assert_eq!(fs::read(&archived[0]).unwrap(), db);
}

#[test]
fn backup_restore_keeps_keys_and_calls() {
    let a = Side::new();
    let vault = a.ready();
    let root = root_of(&vault);
    let id = vault.create_connection(draft("web", "web.example")).unwrap().id;
    let (key, secret) = vault
        .create_access_key(
            "test",
            crate::access::Tier::Full,
            crate::access::DesktopTier::None,
            crate::access::Scope::Connections(vec![id]),
            None,
        )
        .unwrap();
    vault.update_connection(id, draft("web", "other.example")).unwrap();
    let mut call = crate::audit::test_call();
    call.row.connection_id = Some(id);
    call.row.key_id = Some(key.id);
    let (call_id, args) = (call.row.id, call.args);
    vault.record_call(call).unwrap();
    let file = vault.export_backup(PREFS).unwrap();
    let b = Side::new();
    b.stage_fresh(&file, root);
    let restored = b.start();
    assert_eq!(restored.verify_access_key(&secret, 123), Err(crate::access::AccessError::Paused));
    restored.resume_keys(&[key.id]).unwrap();
    assert_eq!(restored.verify_access_key(&secret, 123).unwrap().id, key.id);
    assert!(restored.paused(key.id, id));
    assert_eq!(restored.call_args(call_id).unwrap(), args);
}

fn first_version_backup(edit: impl FnOnce(&Path)) -> (Vec<u8>, RootKey) {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("old.sqlite");
    first_version(&path);
    edit(&path);
    let list = first_version_slots();
    let root = list.direct_root().unwrap();
    let header = Header {
        vault_id: list.vault_id,
        root_key_id: list.root_key_id,
        created: 0,
    };
    let file = seal(&derive_key(&root, &Purpose::Backup), &header, b"{}", &fs::read(&path).unwrap()).unwrap();
    (file, root)
}

#[test]
fn a_first_version_backup_restores() {
    let (file, root) = first_version_backup(|_| {});
    let b = Side::new();
    b.stage_fresh(&file, root);
    let restored = b.start();
    assert_eq!(names(&restored), ["Fixture"]);
    let id = restored.list_connections().unwrap()[0].id;
    assert_eq!(restored.connection_password(id).unwrap().unwrap().as_str(), "fixture-password");
    let keys = restored.list_access_keys().unwrap();
    assert_eq!(keys.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Full", "Read only"]);
    assert!(keys.iter().all(|k| k.desktop == DesktopTier::None && k.paused));
    assert!(restored.costs().unwrap().is_empty());
    let saved = restored.save_costs(&[(None, cost("Fixture", &[id]))]).unwrap();
    assert_eq!(restored.costs().unwrap(), saved);
}

#[test]
fn a_first_version_backup_with_an_extra_column_is_unsafe() {
    for statement in [
        "ALTER TABLE keys ADD COLUMN extra TEXT",
        "ALTER TABLE access_keys ADD COLUMN desktop TEXT NOT NULL DEFAULT 'control'",
    ] {
        let (file, root) = first_version_backup(sql(statement));
        let b = Side::new();
        assert!(matches!(
            check(&b.path, &file, root, b.ready().current().unwrap()),
            Err(VaultError::Backup(BackupError::Unsafe))
        ));
        assert!(b.check_dir_is_empty());
    }
}

#[test]
fn a_full_disk_is_not_an_unsafe_backup() {
    let failed = |code| unsafe_db(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None).into());
    assert!(matches!(failed(rusqlite::ffi::SQLITE_FULL), VaultError::Store(StoreError::Sqlite(_))));
    assert!(matches!(failed(rusqlite::ffi::SQLITE_CORRUPT), VaultError::Backup(BackupError::Unsafe)));
}

#[test]
fn a_restore_staged_by_the_first_version_finishes() {
    for current in [DB_FILE, ROOT_TMP] {
        let (file, _) = first_version_backup(|_| {});
        let a = Side::new();
        a.main.create(&first_version_slots().encode().unwrap()).unwrap();
        first_version(&a.file(DB_FILE));
        a.stage_current(&a.ready(), &file);
        let staged = a.file(STAGE_DIR).join(STAGED_DB);
        for old in [&a.file(DB_FILE), &staged] {
            fs::remove_file(old).unwrap();
        }
        first_version(&staged);
        first_version(&a.file(current));
        sql("UPDATE access_keys SET name='Current' WHERE name='Full'; DELETE FROM access_keys WHERE name='Read only'")(&a.file(current));
        let restored = a.start();
        assert_eq!(names(&restored), ["Fixture"], "{current}");
        let keys = restored.list_access_keys().unwrap();
        assert_eq!(keys.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Current", "Read only"], "{current}");
        assert!(keys.iter().all(|k| k.desktop == DesktopTier::None));
        let [archived] = a.orphans().try_into().unwrap();
        let kept: String = rusqlite::Connection::open(archived)
            .unwrap()
            .query_row("SELECT group_concat(name) FROM access_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, "Current", "{current}");
        assert!(!a.file(ROOT_TMP).exists());
        assert!(!a.file(STAGE_DIR).exists());
    }
}

#[test]
fn live_keys_keep_their_desktop_after_a_restore() {
    use crate::access::{Scope, Tier};
    let a = Side::new();
    let v = a.ready();
    let scope = Scope::Groups(vec![]);
    let (changed, _) = v.create_access_key("changed", Tier::Full, DesktopTier::View, scope.clone(), None).unwrap();
    let file = v.export_backup(PREFS).unwrap();
    v.update_access_key(changed.id, "changed", Tier::Full, DesktopTier::Control, scope.clone(), None)
        .unwrap();
    v.create_access_key("added", Tier::ReadOnly, DesktopTier::View, scope, None).unwrap();
    a.stage_current(&v, &file);
    drop(v);
    let keys = a.start().list_access_keys().unwrap();
    assert_eq!(
        keys.iter().map(|k| (k.name.as_str(), k.desktop)).collect::<Vec<_>>(),
        [("changed", DesktopTier::Control), ("added", DesktopTier::View)]
    );
}

#[test]
fn restore_refuses_other_schema_versions() {
    let (a, file, root) = hostile(sql("PRAGMA user_version=16"));
    assert!(matches!(
        check(&a.path, &file, root, a.ready().current().unwrap()),
        Err(VaultError::Store(StoreError::UnsupportedSchema(16)))
    ));
}

#[test]
fn finish_refuses_a_staged_snapshot_from_another_schema() {
    let sc = scenario();
    sc.stage().unwrap();
    let staged = sc.b.file(STAGE_DIR).join(STAGED_DB);
    sql("PRAGMA user_version=16")(&staged);
    assert!(matches!(sc.b.finish(), Err(VaultError::Store(StoreError::UnsupportedSchema(16)))));
    assert!(staged.exists());
    assert!(sc.b.orphans().is_empty());
    cancel(&sc.b.path, &sc.b.item).unwrap();
    sc.assert_original();
}

#[test]
fn restore_requires_matching_audit_key() {
    for statement in ["DELETE FROM audit_key", "UPDATE audit_key SET public = zeroblob(32)"] {
        let (a, file, root) = hostile(sql(statement));
        assert!(matches!(
            check(&a.path, &file, root, a.ready().current().unwrap()),
            Err(VaultError::Backup(BackupError::Unsafe))
        ));
    }
}

#[test]
fn restore_preserves_revocations_by_hash_through_restart() {
    use crate::access::{AccessError, Scope, Tier};
    let a = Side::new();
    let v = a.ready();
    let root = root_of(&v);
    let make = |name| v.create_access_key(name, Tier::Full, DesktopTier::None, Scope::Groups(vec![]), None).unwrap();
    let (first, token) = make("first");
    let (late, late_token) = make("late");
    let (_, live) = make("live");
    let file = v.export_backup(PREFS).unwrap();
    v.revoke_access_key(first.id).unwrap();
    let revoked = v.list_access_keys().unwrap()[0].revoked_at.unwrap();
    v.store
        .conn
        .execute(
            "UPDATE access_keys SET id=?1 WHERE id=?2",
            params![Uuid::nil().to_string(), first.id.to_string()],
        )
        .unwrap();
    let checked = check(&a.path, &file, root, v.current().unwrap()).unwrap();
    stage(&a.path, &a.item, checked, SETTINGS, None).unwrap();
    v.revoke_access_key(late.id).unwrap();
    drop(v);
    let restored = a.start();
    assert_eq!(restored.verify_access_key(&token, 0), Err(AccessError::Revoked));
    assert_eq!(restored.list_access_keys().unwrap()[0].revoked_at, Some(revoked));
    assert_eq!(restored.verify_access_key(&late_token, 0), Err(AccessError::Revoked));
    assert!(restored.verify_access_key(&live, 0).is_ok());
}

#[test]
fn restores_keep_current_key_policy_new_keys_and_later_revocations() {
    use crate::access::{AccessError, Scope, Tier};
    let a = Side::new();
    let v = a.ready();
    let older = v.export_backup(PREFS).unwrap();

    let (key, token) = v
        .create_access_key("client", Tier::Full, DesktopTier::None, Scope::Groups(vec![]), None)
        .unwrap();

    let newer = v.export_backup(PREFS).unwrap();

    let scope = Scope::Connections(vec![]);
    v.update_access_key(key.id, "limited", Tier::ReadOnly, DesktopTier::None, scope.clone(), Some(100))
        .unwrap();
    let (added, extra) = v.create_access_key("extra", Tier::ReadOnly, DesktopTier::None, scope.clone(), None).unwrap();
    a.stage_current(&v, &newer);
    drop(v);
    let mut v = a.start();
    let current = v.verify_access_key(&token, 0).unwrap();
    assert_eq!((current.tier, current.scope, current.expires_at), (Tier::ReadOnly, scope, Some(100)));
    assert_eq!(v.verify_access_key(&extra, 0).unwrap(), added);
    v.revoke_access_key(key.id).unwrap();
    for backup in [older, newer] {
        a.stage_current(&v, &backup);
        drop(v);
        v = a.start();
    }
    assert_eq!(v.verify_access_key(&token, 0), Err(AccessError::Revoked));
}

mod platform_secrets {
    use super::*;
    use crate::access::{Scope, Tier};
    use crate::platform_secrets::{Platform, SecretDraft};

    fn secret(name: &str) -> SecretDraft {
        SecretDraft {
            name: name.into(),
            platform: Platform::Github,
            note: String::new(),
            vars: vec![("TOKEN".into(), Zeroizing::new("backup-value".into()))],
        }
    }

    #[test]
    fn backup_round_trip_includes_platform_secrets() {
        let a = Side::new();
        let v = a.ready();
        let root = root_of(&v);
        let d = secret("test");
        let s = v.create_platform_secret(&d).unwrap();
        let (key, _) = v
            .create_access_key("key", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), None)
            .unwrap();
        v.set_key_secrets(key.id, &[s.id]).unwrap();
        let file = v.export_backup(PREFS).unwrap();
        let b = Side::new();
        b.stage_fresh(&file, root);
        let restored = b.start();
        assert_eq!(restored.key_secrets(key.id).unwrap(), [s.id]);
        assert!(restored.platform_secret_values(s.id).unwrap() == d.vars);
        assert_eq!(restored.list_platform_secrets().unwrap(), [s]);
    }

    #[test]
    fn restore_keeps_current_grants_that_still_exist() {
        let a = Side::new();
        let v = a.ready();
        let (key, token) = v
            .create_access_key("key", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), None)
            .unwrap();
        let original = secret("kept");
        let kept = v.create_platform_secret(&original).unwrap();
        let revoked = v.create_platform_secret(&secret("revoked")).unwrap();
        v.set_key_secrets(key.id, &[kept.id, revoked.id]).unwrap();
        let file = v.export_backup(PREFS).unwrap();
        a.stage_current(&v, &file);
        let late = v.create_platform_secret(&secret("late")).unwrap();
        let mut changed = secret("changed");
        changed.vars[0].1.push('x');
        v.update_platform_secret(kept.id, &changed).unwrap();
        v.set_key_secrets(key.id, &[]).unwrap();
        v.store.conn.execute("UPDATE access_keys SET id=?1", [Uuid::nil().to_string()]).unwrap();
        v.set_key_secrets(Uuid::nil(), &[kept.id, late.id]).unwrap();
        drop(v);
        let restored = a.start();
        assert_eq!(restored.verify_access_key(&token, 0).unwrap().id, key.id);
        assert_eq!(restored.key_secrets(key.id).unwrap(), [kept.id]);
        assert!(restored.keys_using_secret(late.id).unwrap().is_empty());
        assert!(restored.platform_secret_values(kept.id).unwrap() == original.vars);
        assert_eq!(restored.list_platform_secrets().unwrap(), [kept, revoked]);
    }
}

#[test]
fn host_info_tracks_the_saved_endpoint_after_reopen() {
    let side = Side::new();
    let vault = side.ready();
    let id = vault.create_connection(draft("web", "web.example")).unwrap().id;
    let info = rokan_collect::info("");
    let mut endpoint = rokan_ssh::Endpoint {
        host: "web.example".into(),
        port: 22,
    };
    vault.save_host_info(id, Some(&endpoint), &info).unwrap().unwrap();
    vault.update_connection(id, draft("renamed", "web.example")).unwrap();
    assert!(vault.list_host_info().unwrap().contains_key(&id));
    vault.update_connection(id, draft("renamed", "new.example")).unwrap();
    drop(vault);
    let vault = side.start();
    assert!(!vault.list_host_info().unwrap().contains_key(&id));
    assert!(vault.save_host_info(id, Some(&endpoint), &info).unwrap().is_none());
    endpoint.host = "new.example".into();
    vault.save_host_info(id, Some(&endpoint), &info).unwrap().unwrap();
    let mut changed = draft("renamed", "new.example");
    changed.port = 2222;
    vault.update_connection(id, changed).unwrap();
    assert!(!vault.list_host_info().unwrap().contains_key(&id));
}

#[test]
fn host_info_and_bench_results_survive_restore_and_follow_their_connection() {
    use crate::vault::secrets::BenchResult;
    use rokan_bench::{Disk, Outcome};

    let a = Side::new();
    let vault = a.ready();
    let id = vault.create_connection(draft("kept", "kept.example")).unwrap().id;
    let mut info = rokan_collect::info("");
    info.cpu_model = "Private CPU model".into();
    let endpoint = rokan_ssh::Endpoint {
        host: "kept.example".into(),
        port: 22,
    };
    let at = vault.save_host_info(id, Some(&endpoint), &info).unwrap().unwrap();
    let local = Uuid::nil();
    vault.save_host_info(local, None, &info).unwrap();
    let sealed: Vec<u8> = vault
        .active_store()
        .unwrap()
        .conn
        .query_row("SELECT sealed FROM host_info WHERE connection = ?1", [id.to_string()], |row| row.get(0))
        .unwrap();
    assert!(!sealed.windows(info.cpu_model.len()).any(|s| s == info.cpu_model.as_bytes()));

    let mut record = BenchResult {
        id: 0,
        connection: id,
        at: 123,
        outcome: Outcome {
            version: 0,
            cpu_single: Some(rokan_bench::CpuScore {
                integer: 123,
                deflate: 123,
                sha256: 123,
                matrix: 123,
                total: 123,
            }),
            cpu_multi: None,
            threads: 4,
            memory_gbps: None,
            disk: Disk::NotRun,
            network: rokan_bench::Network::NotRun,
        },
        info: rokan_collect::info(""),
    };
    record.info.cpu_model = "Private CPU model".into();
    record.id = vault.save_bench_result(&record, Some(&endpoint)).unwrap().unwrap();
    let mut local_record = record.clone();
    local_record.connection = Uuid::nil();
    local_record.id = vault.save_bench_result(&local_record, None).unwrap().unwrap();
    let sealed: Vec<u8> = vault
        .active_store()
        .unwrap()
        .conn
        .query_row("SELECT sealed FROM bench_results WHERE id = ?1", [record.id], |row| row.get(0))
        .unwrap();
    for plain in ["Private CPU model", "integer"] {
        assert!(!sealed.windows(plain.len()).any(|w| w == plain.as_bytes()));
    }
    let root = root_of(&vault);
    let file = vault.export_backup(PREFS).unwrap();
    let b = Side::new();
    b.stage_fresh(&file, root);
    let mut vault = b.start();
    assert_eq!(vault.list_bench_results().unwrap(), [local_record.clone(), record.clone()]);

    assert_eq!(vault.list_host_info().unwrap()[&id], (info.clone(), at));
    vault.delete_connection(id).unwrap();
    assert!(vault.save_host_info(id, Some(&endpoint), &info).unwrap().is_none());
    assert_eq!(vault.list_host_info().unwrap()[&local].0, info);
    assert_eq!(vault.list_host_info().unwrap().len(), 1);

    assert!(vault.save_bench_result(&record, Some(&endpoint)).unwrap().is_none());
    assert_eq!(vault.list_bench_results().unwrap(), [local_record.clone()]);

    vault.clear_key();
    assert!(matches!(vault.list_host_info(), Err(VaultError::Locked)));
    assert!(matches!(vault.save_host_info(local, None, &info), Err(VaultError::Locked)));
    assert!(matches!(vault.list_bench_results(), Err(VaultError::Locked)));
    assert!(matches!(vault.save_bench_result(&local_record, None), Err(VaultError::Locked)));
}

#[tokio::test]
async fn backup_before_change_root_restores_with_old_words() {
    use crate::ssh::manager_tests::Prompts;
    use crate::ssh::{ConnectionManager, Settings};
    let side = Side::new();
    let vault = side.ready();
    let id = vault.vault_id();
    let key = vault.generate_ed25519("web").unwrap();
    vault.put_secret("host", "h1", "password", SECRET).unwrap();
    let root = root_of(&vault);
    let file = vault.export_backup(PREFS).unwrap();
    let unlocked = vault.keychain().unlock(Unlock::Stored).unwrap();
    let new = RootKey::generate().unwrap();
    let manager = ConnectionManager::new(
        Arc::new(std::sync::Mutex::new(vault)),
        tokio::runtime::Handle::current(),
        side.path.clone(),
        Arc::new(Prompts::default()),
        Settings::default(),
    );
    manager.change_root(&unlocked, &new, None).unwrap();
    drop(manager);
    let vault = side.ready();
    assert!(matches!(
        check(&side.path, &file, root_of(&vault), vault.current().unwrap()),
        Err(VaultError::Backup(BackupError::OtherRoot))
    ));
    let words = recovery::words(&root);
    let checked = check(&side.path, &file, recovery::parse(words.as_str()).unwrap(), vault.current().unwrap()).unwrap();
    assert!(!checked.same_root);
    assert_eq!(checked.header.vault_id, id);
    drop(vault);
    stage(&side.path, &side.item, checked, SETTINGS, None).unwrap();
    let restored = side.start();
    let private = restored.private_key(key.id).unwrap();
    assert_eq!(private.public_key().to_openssh().unwrap(), key.public_openssh);
    assert_eq!(secret(&restored).as_deref(), Some(SECRET));
}

#[test]
fn preview_counts_backup_and_current() {
    let a = Side::new();
    let v = a.ready();
    for i in 0..12 {
        v.create_connection(draft(&format!("host{i}"), "web.example")).unwrap();
    }
    for i in 0..4 {
        v.generate_ed25519(&format!("key{i}")).unwrap();
    }
    for i in 0..3 {
        v.put_secret("host", &i.to_string(), "password", SECRET).unwrap();
    }
    for i in 0..15 {
        v.record_command(&format!("echo {i}")).unwrap();
    }
    let file = v.export_backup(PREFS).unwrap();
    v.save_costs(&[(None, cost("later", &[])), (None, cost("latest", &[]))]).unwrap();
    v.store.conn.execute("DELETE FROM connections WHERE rowid>9", []).unwrap();
    for i in 1..3 {
        v.delete_secret("host", &i.to_string(), "password").unwrap();
    }
    let checked = check(&a.path, &file, root_of(&v), v.current().unwrap()).unwrap();
    assert_eq!(
        checked.counts(),
        Counts {
            hosts: 12,
            keys: 4,
            secrets: 3,
            commands: 15,
            costs: 0
        }
    );
    assert_eq!(
        checked.current_counts(),
        Some(Counts {
            hosts: 9,
            keys: 4,
            secrets: 1,
            commands: 15,
            costs: 2
        })
    );
}

#[test]
fn restore_from_other_device_pauses_keys() {
    use crate::access::{Scope, Tier};
    for mode in ["same", "other", "missing", "corrupt", "unreadable"] {
        let a = Side::new();
        let v = a.ready();
        for name in ["one", "two", "revoked"] {
            let (k, _) = v.create_access_key(name, Tier::Full, DesktopTier::None, Scope::Groups(vec![]), None).unwrap();
            if name == "revoked" {
                v.revoke_access_key(k.id).unwrap();
            }
        }
        let file = v.export_backup(PREFS).unwrap();
        a.stage_current(&v, &file);
        drop(v);
        if mode == "corrupt" {
            fs::write(a.file("device-id"), b"invalid").unwrap();
        }
        if mode == "unreadable" {
            fs::remove_file(a.file("device-id")).unwrap();
            fs::create_dir(a.file("device-id")).unwrap();
        }
        if mode == "other" {
            fs::remove_file(a.file("device-id")).unwrap();
        }
        if mode == "missing" {
            Connection::open(a.file(STAGE_DIR).join(STAGED_DB))
                .unwrap()
                .execute("DELETE FROM meta WHERE key='device_id'", [])
                .unwrap();
        }
        let restored = a.start();
        let keys = restored.list_access_keys().unwrap();
        assert_eq!(keys.iter().filter(|k| k.paused).count(), if mode == "same" { 0 } else { 2 });
        assert!(!keys[2].paused);
        restored.resume_all_keys().unwrap();
        assert!(!restored.list_access_keys().unwrap().iter().any(|k| k.paused));
    }
}

#[test]
fn paused_keys_require_resume_and_live_pauses_survive_restore() {
    use crate::access::{AccessError, Scope, Tier};
    let a = Side::new();
    let v = a.ready();
    let (key, token) = v.create_access_key("key", Tier::Full, DesktopTier::None, Scope::Groups(vec![]), None).unwrap();
    v.store.conn.execute("UPDATE access_keys SET paused_at=123", []).unwrap();
    assert_eq!(v.verify_access_key(&token, 0), Err(AccessError::Paused));
    v.resume_keys(&[key.id]).unwrap();
    assert_eq!(v.verify_access_key(&token, 0).unwrap().id, key.id);
    let id = v.create_connection(draft("web", "web.example")).unwrap().id;
    let (first, _) = v
        .create_access_key("first", Tier::Full, DesktopTier::None, Scope::Connections(vec![id]), None)
        .unwrap();
    let (second, token) = v
        .create_access_key("second", Tier::Full, DesktopTier::None, Scope::Groups(vec![]), None)
        .unwrap();
    let file = v.export_backup(PREFS).unwrap();
    v.store
        .conn
        .execute(
            "UPDATE access_keys SET id=?1 WHERE id=?2",
            params![Uuid::nil().to_string(), first.id.to_string()],
        )
        .unwrap();
    v.update_connection(id, draft("web", "changed.example")).unwrap();
    v.store
        .conn
        .execute("UPDATE access_keys SET paused_at=12 WHERE id=?1", [second.id.to_string()])
        .unwrap();
    a.stage_current(&v, &file);
    drop(v);
    let restored = a.start();
    assert!(restored.paused(first.id, id));
    assert_eq!(restored.verify_access_key(&token, 0), Err(AccessError::Paused));
}

const PASSWORD: Option<(&[u8], Params)> = Some((b"pw", TEST_PARAMS));

struct PasswordOnly {
    tmp: tempfile::TempDir,
    main: Arc<FileKeyStore>,
    item: FileKeyStore,
}

impl PasswordOnly {
    fn new() -> (Self, Vault) {
        let tmp = tempfile::tempdir().unwrap();
        let side = Self {
            main: Arc::new(FileKeyStore::new(tmp.path().join("vault-slots.json"))),
            item: FileKeyStore::new(tmp.path().join("vault-restore.json")),
            tmp,
        };
        let OpenOutcome::PasswordNeeded(dir) = side.open() else {
            panic!("expected PasswordNeeded")
        };
        let vault = Vault::create(dir, side.main.clone(), PASSWORD.unwrap()).unwrap();
        vault.put_secret("host", "h1", "password", SECRET).unwrap();
        (side, vault)
    }

    fn open(&self) -> OpenOutcome {
        Vault::open(DataDir::open(self.tmp.path()).unwrap(), self.main.clone()).unwrap()
    }

    fn lose_root(&self) -> OrphanedVault {
        self.main.delete().unwrap();
        match self.open() {
            OpenOutcome::RootMissing(orphan) => orphan,
            other => panic!("expected RootMissing, got {other:?}"),
        }
    }

    fn unlocked(&self) -> Vault {
        let OpenOutcome::Ready(mut vault) = self.open() else {
            panic!("expected Ready")
        };
        assert!(vault.is_locked());
        vault.set_key(&password_root(&vault)).unwrap();
        vault
    }

    fn check(&self, file: &[u8], root: &RootKey, vault: &Vault) -> Checked {
        check(self.tmp.path(), file, root.clone(), vault.current().unwrap()).unwrap()
    }

    fn files(&self) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        let (mut files, mut dirs) = (std::collections::BTreeMap::new(), vec![self.tmp.path().to_path_buf()]);
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    files.insert(path.clone(), fs::read(path).unwrap());
                }
            }
        }
        files
    }

    fn assert_no_root(&self, step: &str, roots: &[&RootKey]) {
        let files = self.files();
        assert!(files.len() > 2, "{step}");
        for (path, bytes) in files {
            for root in roots {
                let hex = hex::encode(root.as_bytes());
                for needle in [root.as_bytes().as_slice(), hex.as_bytes(), hex.to_uppercase().as_bytes()] {
                    assert!(!bytes.windows(needle.len()).any(|window| window == needle), "{step}: {path:?}");
                }
            }
        }
    }
}

fn password_root(vault: &Vault) -> RootKey {
    vault.keychain().unlock(Unlock::Password(b"pw")).unwrap().root().clone()
}

#[test]
fn no_flow_leaves_the_root_on_disk() {
    let (other, vault) = PasswordOnly::new();
    let foreign = password_root(&vault);
    let file = vault.export_backup(PREFS).unwrap();
    drop((vault, other));

    let (side, vault) = PasswordOnly::new();
    let first = password_root(&vault);
    side.assert_no_root("create", &[&first]);
    drop(vault);
    side.assert_no_root("close", &[&first]);

    let vault = side.lose_root().recover(&first, PASSWORD).unwrap();
    side.assert_no_root("recover", &[&first]);
    drop(vault);
    assert_eq!(secret(&side.unlocked()).as_deref(), Some(SECRET));

    let vault = side.lose_root().reset(PASSWORD).unwrap();
    let second = password_root(&vault);
    assert_ne!(first.as_bytes(), second.as_bytes());
    let roots = [&first, &second, &foreign];
    side.assert_no_root("reset", &roots);

    stage(side.tmp.path(), &side.item, side.check(&file, &foreign, &vault), SETTINGS, PASSWORD).unwrap();
    side.assert_no_root("stage", &roots);
    drop(vault);
    finish(side.tmp.path(), &*side.main, &side.item).unwrap();
    side.assert_no_root("finish", &roots);
    let vault = side.unlocked();
    side.assert_no_root("restored", &roots);
    assert_eq!(password_root(&vault).as_bytes(), foreign.as_bytes());
    assert_eq!(secret(&vault).as_deref(), Some(SECRET));
}

#[test]
fn password_is_required_before_anything_changes() {
    fn refused<T>(result: Result<T, VaultError>) {
        assert!(matches!(result, Err(VaultError::PasswordRequired)));
    }
    let empty = (b"".as_slice(), TEST_PARAMS);

    let (other, vault) = PasswordOnly::new();
    let foreign = password_root(&vault);
    let file = vault.export_backup(PREFS).unwrap();
    drop(vault);
    fs::remove_dir_all(other.tmp.path()).unwrap();
    let OpenOutcome::PasswordNeeded(dir) = other.open() else {
        panic!("expected PasswordNeeded")
    };
    fs::write(other.tmp.path().join("rokan.init.sqlite"), b"torn").unwrap();
    let before = other.files();
    refused(Vault::create(dir, other.main.clone(), empty));
    assert_eq!(other.files(), before);

    let (side, vault) = PasswordOnly::new();
    let root = password_root(&vault);
    let keychain = vault.keychain();
    drop(side.check(&file, &foreign, &vault));
    let before = side.files();
    for password in [None, Some(empty)] {
        refused(keychain.prepare(&keychain.unlock(Unlock::Password(b"pw")).unwrap(), password));
        refused(stage(side.tmp.path(), &side.item, side.check(&file, &foreign, &vault), SETTINGS, password));
        assert_eq!(side.files(), before);
    }
    drop(vault);

    drop(side.lose_root());
    let before = side.files();
    for password in [None, Some(empty)] {
        refused(side.lose_root().recover(&root, password));
        refused(side.lose_root().reset(password));
        assert_eq!(side.files(), before);
    }
}

#[test]
fn restoring_a_backup_of_the_same_root_keeps_the_password() {
    let (side, vault) = PasswordOnly::new();
    let root = password_root(&vault);
    let file = vault.export_backup(PREFS).unwrap();
    stage(side.tmp.path(), &side.item, side.check(&file, &root, &vault), SETTINGS, None).unwrap();
    drop(vault);
    finish(side.tmp.path(), &*side.main, &side.item).unwrap();
    assert_eq!(secret(&side.unlocked()).as_deref(), Some(SECRET));
}
