//! Plugin storage, admission, list, recovery and the audit log, and the agent's half of a script call, against a
//! temporary layout and a fake engine (a shell script that records the request it is sent). Packages are made with
//! the vendored writer. As a non-root user the tests trust the temporary root as `files::walk` does and expect files
//! owned by the test user where the agent's are owned by root.
use super::*;
use crate::access::Caller;
use crate::manage::plugin::run;
use crate::manage::plugin::store::{self, Admitted, Stored};
use crate::manage::plugin::{Plugins, audit};
use rokan_collect::plugins::*;
use rokan_plugin_core::call::Function;
use rokan_plugin_core::manifest::Manifest;
use rokan_plugin_core::package::{self, Entry};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;

const MANIFEST: &str = r#"{"api":1,"id":"demo","version":"1.0.0","name":{"en":"Demo"},"summary":{"en":"Demo"},"author":"Rokan","agent":"0.1.0",
"queries":[{"id":"keys","label":{"en":"Keys"},"columns":[{"id":"name","label":{"en":"Name"},"chars":"a-z","max":8}]}]}"#;

fn requests(f: &Fixture) -> Vec<Value> {
    fs::read_to_string(f.dir.path().join("requests"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn plugins(f: &mut Fixture, engine: PathBuf) {
    let manager = &mut f.server_mut().manager;
    manager.plugins = Arc::new(Plugins::new(engine, manager.plugins.root.clone(), manager.plugins.data.clone()));
}

#[test]
fn a_script_call_carries_this_hosts_ctx_and_the_contract_time_limits() {
    let mut f = Fixture::new();
    fake(&f.dir, "apt-get", "exit 0");
    fake(&f.dir, "engine", r#"cat >> "${0%/*}/requests"; echo >> "${0%/*}/requests"; echo '{"ok":[]}'"#);
    let engine = f.dir.path().join("engine");
    plugins(&mut f, engine);
    fs::create_dir(f.dir.path().join("etc")).unwrap();
    fs::write(f.dir.path().join("etc/os-release"), "NAME=\"Debian GNU/Linux\"\nID=debian\nVERSION_ID=\"13\"\n").unwrap();
    let manager = &f.server.manager;
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let data = f.dir.path().join("data");
    for function in [Function::Install, Function::Query("keys".into())] {
        let ctx = run::host_ctx(manager, &manifest, f.dir.path(), &data, None, None);
        run::call(&manager.plugins.engine, &manifest, ctx, &function, None, &|| false, &mut |_| {}).unwrap();
    }
    let sent = requests(&f);
    assert_eq!(
        sent.iter()
            .map(|r| (r["function"].as_str().unwrap(), r["seconds"].as_u64().unwrap()))
            .collect::<Vec<_>>(),
        [("install", 1800), ("queries.keys", 30)]
    );
    let ctx = &sent[0]["ctx"];
    assert_eq!(
        (&ctx["distro"], &ctx["distro_version"], &ctx["package_manager"]),
        (&Value::from("debian"), &Value::from("13"), &Value::from("apt"))
    );
}

#[test]
fn a_cancelled_call_never_starts_the_engine() {
    let mut f = Fixture::new();
    fake(&f.dir, "engine", r#"cat >> "${0%/*}/requests"; echo >> "${0%/*}/requests"; echo '{"ok":[]}'"#);
    let engine = f.dir.path().join("engine");
    plugins(&mut f, engine);
    let manager = &f.server.manager;
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let ctx = run::host_ctx(manager, &manifest, f.dir.path(), f.dir.path(), None, None);
    let error = run::call(&manager.plugins.engine, &manifest, ctx, &Function::Install, None, &|| true, &mut |_| {}).unwrap_err();
    assert_eq!(error.kind, rokan_plugin_core::call::Kind::Cancelled);
    assert!(requests(&f).is_empty());
}

#[test]
fn ctx_skips_an_os_release_that_is_not_a_small_regular_file() {
    let f = Fixture::new();
    let etc = f.dir.path().join("etc");
    fs::create_dir(&etc).unwrap();
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let release = etc.join("os-release");
    let path = std::ffi::CString::new(release.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let manager = f.server.manager.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ctx = run::host_ctx(&manager, &manifest, Path::new("/"), Path::new("/"), None, None);
        tx.send((ctx.distro, ctx.distro_version)).unwrap();
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), (None, None));
    fs::remove_file(&release).unwrap();
    fs::write(&release, format!("ID=debian\nVERSION_ID=13\n{}", "#".repeat(128 * 1024))).unwrap();
    let manifest = Manifest::from_json(MANIFEST.as_bytes()).unwrap();
    let ctx = run::host_ctx(&f.server.manager, &manifest, Path::new("/"), Path::new("/"), None, None);
    assert_eq!((ctx.distro, ctx.distro_version), (None, None));
}

fn manifest(id: &str, version: &str, extra: &str) -> String {
    format!(
        r#"{{"api":1,"id":"{id}","version":"{version}","name":{{"en":"Demo"}},"summary":{{"en":"Demo"}},"author":"Rokan","agent":"0.1.0",
"ports":[{{"port":6379,"protocol":"tcp","label":{{"en":"Demo"}}}}]{extra}}}"#
    )
}

fn entry(path: &str, executable: bool, data: &[u8]) -> Entry {
    Entry {
        path: path.into(),
        executable,
        data: data.into(),
    }
}

fn archive(id: &str, version: &str, extra: &str, files: &[Entry]) -> Vec<u8> {
    package::write(manifest(id, version, extra).as_bytes(), files)
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn dir(version: &str, bytes: &[u8]) -> String {
    format!("{version}-{}", sha(bytes))
}

fn in_child(name: &str, var: &str) -> bool {
    if std::env::var_os(var).is_some() {
        return true;
    }
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("manage::tests::plugins::{name}")])
        .env(var, "1")
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "{name}");
    false
}

fn host() -> Fixture {
    let f = Fixture::new();
    fake(&f.dir, "systemctl", "exit 0");
    fake(&f.dir, "apt-get", "exit 0");
    f
}

fn caller(f: &Fixture, uid: u32) -> Caller {
    Caller {
        uid,
        gid: unsafe { libc::getegid() },
        name: "alice".into(),
        home: f.dir.path().into(),
    }
}

fn me() -> u32 {
    unsafe { libc::geteuid() }
}

fn admit(f: &Fixture, bytes: &[u8], source: PluginSource, scripts_ok: bool) -> Result<Admitted, ManageError> {
    let path = f.dir.path().join("upload.tar.gz");
    fs::write(&path, bytes).unwrap();
    admit_as(f, &caller(f, me()), path.to_str().unwrap(), &sha(bytes), source, scripts_ok)
}

fn admit_as(f: &Fixture, caller: &Caller, path: &str, sha256: &str, source: PluginSource, scripts_ok: bool) -> Result<Admitted, ManageError> {
    let m = &f.server.manager;
    let package = store::receive(m, caller, path, sha256)?;
    let expected = store::take(&m.plugins, &package.manifest.id)?.and_then(|r| r.stored.current.or(r.stored.target));
    let admitted = store::register(m, package, sha256, source, scripts_ok, expected.as_ref().map(|r| r.sha256.as_str()), None)?;
    store::save(&m.plugins, &admitted.stored).inspect_err(|_| admitted.change.undo(&m.plugins))?;
    Ok(admitted)
}

fn damaged() -> ManageError {
    ManageError::Plugin {
        fault: PluginFault::State {
            state: Some(PluginState::Damaged),
        },
    }
}

fn refused(result: Result<Admitted, ManageError>) -> ManageError {
    result.err().expect("admitted")
}

fn package_fault(error: &ManageError) -> &str {
    match error {
        ManageError::Plugin {
            fault: PluginFault::Package { message },
        } => message,
        other => panic!("{other:?}"),
    }
}

fn tree(dir: &Path) -> Vec<String> {
    fn visit(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries {
            let path = entry.unwrap().path();
            let meta = path.symlink_metadata().unwrap();
            let kind = if meta.is_dir() { "d" } else { "f" };
            out.push(format!("{} {kind}{:o}", path.strip_prefix(base).unwrap().display(), meta.mode() & 0o7777));
            if meta.is_dir() {
                visit(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(dir, dir, &mut out);
    out.sort();
    out
}

fn stored(f: &Fixture, id: &str) -> Stored {
    loaded(&f.server.manager.plugins, id).unwrap().unwrap()
}

fn loaded(p: &Plugins, id: &str) -> Result<Option<Stored>, ManageError> {
    store::load(p, id).map(|r| r.map(|r| r.stored))
}

fn plant(p: &Plugins, id: &str, r: &store::StoredRelease) {
    let dir = p.root.join(id).join(format!("{}-{}", r.version, r.sha256));
    fs::create_dir_all(&dir).unwrap();
    for level in [p.root.as_path(), &p.root.join(id), &dir] {
        fs::set_permissions(level, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(dir.join("plugin.json"), manifest(id, &r.version, "")).unwrap();
}

fn installed(f: &Fixture, id: &str) {
    let mut s = stored(f, id);
    s.current = s.target.take();
    s.state = PluginState::Installed;
    s.step = None;
    store::save(&f.server.manager.plugins, &s).unwrap();
}

fn release_dir(f: &Fixture, id: &str, r: &store::StoredRelease) -> PathBuf {
    store::release_dir(&f.server.manager.plugins, id, r).unwrap()
}

#[test]
fn admission_refuses_hostile_uploads() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let dir = f.dir.path();
    let good = archive("demo", "1.0.0", "", &[]);
    let file = dir.join("upload.tar.gz");
    fs::write(&file, &good).unwrap();
    let link = dir.join("link");
    symlink(&file, &link).unwrap();
    let fifo = dir.join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let big = dir.join("big");
    fs::File::create(&big).unwrap().set_len(package::MAX_ARCHIVE + 1).unwrap();
    let path = |p: &Path| p.to_str().unwrap().to_owned();
    for (what, path, uid, sum) in [
        ("symlink", path(&link), me(), sha(&good)),
        ("another owner", path(&file), me() ^ 1, sha(&good)),
        ("directory", path(dir), me(), sha(&good)),
        ("fifo", path(&fifo), me(), sha(&good)),
        (
            "relative path",
            "Cargo.toml".into(),
            Path::new("Cargo.toml").metadata().unwrap().uid(),
            sha(&fs::read("Cargo.toml").unwrap()),
        ),
        ("over MAX_ARCHIVE", path(&big), me(), sha(&good)),
    ] {
        let result = admit_as(&f, &caller(&f, uid), &path, &sum, PluginSource::File, true);
        assert_eq!(refused(result), ManageError::Invalid, "{what}");
        assert!(!p.root.join("demo").exists() && !p.data.join(".incoming").exists(), "{what}");
    }
    let wrong = admit_as(&f, &caller(&f, me()), &path(&file), &"0".repeat(64), PluginSource::File, true);
    assert!(package_fault(&refused(wrong)).contains("SHA-256"));
    let manifest = manifest("demo", "1.0.0", "");
    for (what, bytes, message) in [
        (
            "gzip bomb",
            package::write(manifest.as_bytes(), &[entry("big", false, &vec![0; package::MAX_TAR])]),
            "unpacks to more than",
        ),
        (
            "../x",
            package::write(manifest.as_bytes(), &[entry("../x", false, b"x")]),
            "../x: paths are relative",
        ),
        ("not gzip", b"plain text".to_vec(), "gzip header"),
    ] {
        let error = refused(admit(&f, &bytes, PluginSource::File, true));
        assert!(package_fault(&error).contains(message), "{what}: {error:?}");
        assert!(!p.root.join("demo").exists() && !p.data.join(".incoming").exists(), "{what}");
    }
    assert!(!dir.join("x").exists() && !p.root.join("x").exists());
    assert_eq!(tree(&p.data), Vec::<String>::new());
}

#[test]
fn incoming_is_exclusive_and_reclaimed_when_stale() {
    use std::time::SystemTime;
    let f = host();
    let p = f.server.manager.plugins.clone();
    fs::create_dir_all(&p.data).unwrap();
    let incoming = p.data.join(".incoming");
    let good = archive("demo", "1.0.0", "", &[]);
    for (age, busy) in [(599, true), (601, false)] {
        fs::File::create(&incoming)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
        let result = admit(&f, &good, PluginSource::File, true);
        assert_eq!(result.as_ref().err(), busy.then_some(&ManageError::Busy), "{age}");
        assert_eq!(incoming.exists(), busy);
    }
}

#[test]
fn admission_refusals() {
    let server = entry("server.js", false, b"export function install() {}");
    type Case = (&'static str, fn(&Fixture), Vec<u8>, PluginSource, bool, PluginFault);
    let cases: Vec<Case> = vec![
        (
            "agent too old",
            |_| {},
            package::write(manifest("demo", "1.0.0", "").replace("0.1.0", "99.0.0").as_bytes(), &[]),
            PluginSource::File,
            false,
            PluginFault::Unsupported {
                reason: PluginUnsupported::AgentVersion { needs: "99.0.0".into() },
            },
        ),
        (
            "no systemd",
            |f| fs::remove_file(f.dir.path().join("systemctl")).unwrap(),
            archive("demo", "1.0.0", "", &[]),
            PluginSource::File,
            false,
            PluginFault::Unsupported {
                reason: PluginUnsupported::Systemd,
            },
        ),
        (
            "no installer",
            |f| fs::remove_file(f.dir.path().join("apt-get")).unwrap(),
            archive("demo", "1.0.0", "", &[]),
            PluginSource::File,
            false,
            PluginFault::Unsupported {
                reason: PluginUnsupported::PackageManager,
            },
        ),
        (
            "manager not covered",
            |_| {},
            archive("demo", "1.0.0", r#","packages":{"dnf":["redis"]}"#, &[]),
            PluginSource::File,
            false,
            PluginFault::Unsupported {
                reason: PluginUnsupported::PackageManager,
            },
        ),
        (
            "no docker",
            |_| {},
            archive("demo", "1.0.0", r#","requires":["docker"]"#, &[]),
            PluginSource::File,
            false,
            PluginFault::Unsupported {
                reason: PluginUnsupported::Docker,
            },
        ),
        (
            "docker without compose",
            |f| fake(&f.dir, "docker", "exit 1"),
            archive("demo", "1.0.0", r#","requires":["docker"]"#, &[]),
            PluginSource::File,
            false,
            PluginFault::Unsupported {
                reason: PluginUnsupported::Docker,
            },
        ),
        (
            "lower version",
            |f| {
                admit(f, &archive("demo", "1.1.0", "", &[]), PluginSource::File, false).unwrap();
                installed(f, "demo");
            },
            archive("demo", "1.0.0", "", &[]),
            PluginSource::File,
            false,
            PluginFault::Older { installed: "1.1.0".into() },
        ),
        (
            "file over official",
            |f| {
                admit(f, &archive("demo", "1.0.0", "", &[]), PluginSource::Official, false).unwrap();
                installed(f, "demo");
            },
            archive("demo", "1.1.0", "", &[]),
            PluginSource::File,
            false,
            PluginFault::Official,
        ),
        (
            "scripts not confirmed",
            |_| {},
            archive("demo", "1.0.0", "", &[entry("server.js", false, b"")]),
            PluginSource::File,
            false,
            PluginFault::ScriptsNotConfirmed,
        ),
        (
            "uninstall failed",
            |f| {
                admit(f, &archive("demo", "1.0.0", "", &[]), PluginSource::File, false).unwrap();
                let mut s = stored(f, "demo");
                (s.state, s.step) = (PluginState::UninstallFailed, Some(PluginStep::Uninstall));
                s.failure = Some(PluginFailure {
                    step: PluginStep::Uninstall,
                    cause: PluginCause::Interrupted,
                });
                s.uninstall = Some(UninstallOptions {
                    stop_services: false,
                    remove_packages: false,
                    remove_data: true,
                });
                store::save(&f.server.manager.plugins, &s).unwrap();
            },
            archive("demo", "1.0.0", "", &[]),
            PluginSource::File,
            true,
            PluginFault::State {
                state: Some(PluginState::UninstallFailed),
            },
        ),
        (
            "versions compare by number",
            |f| {
                admit(f, &archive("demo", "1.10.0", "", &[]), PluginSource::File, false).unwrap();
                installed(f, "demo");
            },
            archive("demo", "1.9.0", "", &[]),
            PluginSource::File,
            false,
            PluginFault::Older { installed: "1.10.0".into() },
        ),
        (
            "damaged state",
            |f| fs::write(f.server.manager.plugins.data.join("demo/state.json"), "{").unwrap(),
            archive("demo", "1.0.0", "", &[]),
            PluginSource::File,
            true,
            PluginFault::State {
                state: Some(PluginState::Damaged),
            },
        ),
    ];
    for (what, setup, bytes, source, scripts_ok, fault) in cases {
        let f = host();
        let p = f.server.manager.plugins.clone();
        fs::create_dir_all(p.data.join("demo")).unwrap();
        setup(&f);
        let state = || fs::read(p.data.join("demo/state.json")).ok();
        let (root, data, before) = (tree(&p.root), tree(&p.data), state());
        let error = refused(admit(&f, &bytes, source, scripts_ok));
        assert_eq!(error, ManageError::Plugin { fault }, "{what}");
        assert_eq!((tree(&p.root), tree(&p.data), state()), (root, data, before), "{what}");
    }
    let f = host();
    fake(&f.dir, "docker", r#"[ "$*" = "compose version" ]"#);
    let docker = archive("demo", "1.0.0", r#","requires":["docker"],"packages":{"apt":["redis"]}"#, &[server]);
    assert!(admit(&f, &docker, PluginSource::Official, true).is_ok());
    installed(&f, "demo");
    assert!(admit(&f, &archive("demo", "1.10.0", "", &[]), PluginSource::Official, false).is_ok());
    let f = host();
    let data = archive("demo", "1.0.0", "", &[entry("Server.js", false, b"not a script")]);
    assert_eq!(
        admit(&f, &data, PluginSource::File, false).unwrap().stored.target.unwrap().files,
        BTreeMap::new()
    );
}

#[test]
fn admission_unpacks_registers_and_decides_install_or_update() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let files = [entry("server.js", false, b"export function install() {}"), entry("ui.js", false, b"ui")];
    let first = archive("demo", "1.0.0", "", &files);
    let admitted = admit(&f, &first, PluginSource::File, true).unwrap();
    assert_eq!(
        (
            admitted.stored.id.as_str(),
            admitted.update,
            admitted.stored.target.as_ref().unwrap().version.as_str()
        ),
        ("demo", false, "1.0.0")
    );
    let release = |version: &str, bytes: &[u8]| store::StoredRelease {
        version: version.into(),
        source: PluginSource::File,
        sha256: sha(bytes),
        files: BTreeMap::from([("server.js".into(), sha(&files[0].data)), ("ui.js".into(), sha(b"ui"))]),
        scripts_ok: true,
        source_version: None,
    };
    let expected = Stored {
        format: 1,
        id: "demo".into(),
        current: None,
        target: Some(release("1.0.0", &first)),
        state: PluginState::Installing,
        step: Some(PluginStep::Prepare),
        failure: None,
        adopted: None,
        added: Vec::new(),
        uninstall: None,
    };
    assert_eq!((&admitted.stored, &stored(&f, "demo")), (&expected, &expected));
    let one = dir("1.0.0", &first);
    assert_eq!(
        tree(&p.root),
        [
            "demo d755".into(),
            format!("demo/{one} d755"),
            format!("demo/{one}/plugin.json f644"),
            format!("demo/{one}/server.js f644"),
            format!("demo/{one}/ui.js f644"),
        ]
    );
    assert_eq!(tree(&p.data), ["demo d700", "demo/data d700", "demo/state.json f600"]);
    assert_eq!(
        fs::read(p.root.join(format!("demo/{one}/plugin.json"))).unwrap(),
        manifest("demo", "1.0.0", "").as_bytes()
    );
    assert_eq!(release_dir(&f, "demo", &release("1.0.0", &first)), p.root.join(format!("demo/{one}")));
    installed(&f, "demo");
    let second = archive("demo", "1.1.0", "", &files);
    let admitted = admit(&f, &second, PluginSource::File, true).unwrap();
    assert!(admitted.update);
    let s = stored(&f, "demo");
    assert_eq!(
        (s.state, s.current.unwrap().version, s.target.unwrap().version),
        (PluginState::Updating, "1.0.0".into(), "1.1.0".into())
    );
    assert!(p.root.join(format!("demo/{one}")).is_dir() && p.root.join(format!("demo/{}/server.js", dir("1.1.0", &second))).is_file());
}

#[test]
fn same_version_reinstall_keeps_each_release_in_its_own_directory() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let old = package::write(
        manifest("demo", "1.0.0", r#","summary":{"en":"Old"}"#)
            .replace(r#""summary":{"en":"Demo"},"#, "")
            .as_bytes(),
        &[entry("server.js", false, b"old"), entry("lib/a.js", false, b"a")],
    );
    let new = archive("demo", "1.0.0", "", &[entry("server.js", false, b"new")]);
    admit(&f, &old, PluginSource::File, true).unwrap();
    installed(&f, "demo");
    let admitted = admit(&f, &new, PluginSource::File, true).unwrap();
    assert!(!admitted.update);
    let s = stored(&f, "demo");
    let (current, target) = (s.current.clone().unwrap(), s.target.clone().unwrap());
    assert_eq!(
        (s.state, current.sha256.clone(), target.sha256.clone()),
        (PluginState::Installing, sha(&old), sha(&new))
    );
    let (a, b) = (dir("1.0.0", &old), dir("1.0.0", &new));
    let mut expected = vec![
        format!("{a} d755"),
        format!("{a}/lib d755"),
        format!("{a}/lib/a.js f644"),
        format!("{a}/plugin.json f644"),
        format!("{a}/server.js f644"),
        format!("{b} d755"),
        format!("{b}/plugin.json f644"),
        format!("{b}/server.js f644"),
    ];
    expected.sort();
    assert_eq!(tree(&p.root.join("demo")), expected);
    assert_eq!(fs::read(release_dir(&f, "demo", &current).join("server.js")).unwrap(), b"old");
    assert_eq!(fs::read(release_dir(&f, "demo", &target).join("server.js")).unwrap(), b"new");
    let mut s = stored(&f, "demo");
    (s.state, s.failure) = (
        PluginState::InstallFailed,
        Some(PluginFailure {
            step: PluginStep::Prepare,
            cause: PluginCause::Interrupted,
        }),
    );
    store::save(&p, &s).unwrap();
    let listed = |f: &Fixture| {
        let list = store::list(&f.server.manager.plugins).unwrap();
        let plugin = list[0].clone();
        (plugin.current.unwrap(), plugin.target.unwrap())
    };
    let (shown_current, shown_target) = listed(&f);
    assert!(shown_current.manifest.contains("Old") && !shown_target.manifest.contains("Old"));
    assert_eq!(
        (shown_current.files.clone(), shown_target.files.clone()),
        (
            BTreeMap::from([("server.js".into(), sha(b"old"))]),
            BTreeMap::from([("server.js".into(), sha(b"new"))])
        )
    );
    let staging = p.root.join(format!("demo/.new-{b}"));
    fs::create_dir(&staging).unwrap();
    let crashed = archive("demo", "1.1.0", "", &[]);
    fs::create_dir(p.root.join(format!("demo/{}", dir("1.1.0", &crashed)))).unwrap();
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(tree(&p.root.join("demo")), expected);
    assert_eq!(listed(&f), (shown_current, shown_target));
}

#[test]
fn a_replaced_target_is_removed_once_nothing_names_it() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let packages: Vec<Vec<u8>> = ["1.0.0", "1.1.0", "1.2.0"].iter().map(|v| archive("demo", v, "", &[])).collect();
    let update_failed = |f: &Fixture| {
        let mut s = stored(f, "demo");
        (s.state, s.failure) = (
            PluginState::UpdateFailed,
            Some(PluginFailure {
                step: PluginStep::Prepare,
                cause: PluginCause::Interrupted,
            }),
        );
        store::save(&f.server.manager.plugins, &s).unwrap();
    };
    let names = |f: &Fixture| {
        tree(&f.server.manager.plugins.root.join("demo"))
            .into_iter()
            .filter(|line| !line.contains('/'))
            .collect::<Vec<_>>()
    };
    admit(&f, &packages[0], PluginSource::File, false).unwrap();
    installed(&f, "demo");
    admit(&f, &packages[1], PluginSource::File, false).unwrap();
    update_failed(&f);
    admit(&f, &packages[1], PluginSource::File, false).unwrap();
    let kept = |version: &str, bytes: &[u8]| format!("{} d755", dir(version, bytes));
    assert_eq!(names(&f), [kept("1.0.0", &packages[0]), kept("1.1.0", &packages[1])]);
    update_failed(&f);
    let admitted = admit(&f, &packages[2], PluginSource::File, false).unwrap();
    let both = [kept("1.0.0", &packages[0]), kept("1.1.0", &packages[1]), kept("1.2.0", &packages[2])];
    assert_eq!(names(&f), both, "until the task runs the previous state can come back");
    store::settle(&p, &admitted.stored);
    assert_eq!(names(&f), [kept("1.0.0", &packages[0]), kept("1.2.0", &packages[2])]);
    assert!(p.root.join("demo").join(dir("1.2.0", &packages[2])).join("plugin.json").is_file());
}

#[test]
fn only_a_release_directory_the_registration_names_is_reused() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[]);
    admit(&f, &bytes, PluginSource::File, false).unwrap();
    installed(&f, "demo");
    let release = p.root.join("demo").join(dir("1.0.0", &bytes));
    let inode = |path: &Path| path.metadata().unwrap().ino();
    let before = inode(&release);
    admit(&f, &bytes, PluginSource::File, false).unwrap();
    assert_eq!(inode(&release), before, "named and checked: reused");
    installed(&f, "demo");
    fs::set_permissions(&release, fs::Permissions::from_mode(0o775)).unwrap();
    assert_eq!(
        refused(admit(&f, &bytes, PluginSource::File, false)),
        damaged(),
        "a registration naming it is damaged"
    );
    fs::remove_file(p.data.join("demo/state.json")).unwrap();
    assert!(matches!(refused(admit(&f, &bytes, PluginSource::File, false)), ManageError::Failed { .. }));
    assert!(release.exists(), "an orphan that fails the check is not deleted");
    fs::set_permissions(&release, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(release.join("plugin.json"), "{").unwrap();
    fs::write(release.join("planted.js"), "x").unwrap();
    assert_eq!(admit(&f, &bytes, PluginSource::File, false).unwrap().stored.state, PluginState::Installing);
    let one = dir("1.0.0", &bytes);
    assert_eq!(tree(&p.root.join("demo")), [format!("{one} d755"), format!("{one}/plugin.json f644")]);
    assert_eq!(
        stored(&f, "demo").state,
        PluginState::Installing,
        "an orphan with a damaged manifest is replaced"
    );
}

#[test]
fn a_reinstall_repairs_a_changed_release() {
    let files = [
        entry("bin/run.sh", true, b"#!/bin/sh\n"),
        entry("lib/a.js", false, b"a"),
        entry("server.js", false, b"server"),
    ];
    let bytes = archive("demo", "1.0.0", "", &files);
    let one = dir("1.0.0", &bytes);
    let contents = |release: &Path| ["plugin.json", "bin/run.sh", "lib/a.js", "server.js"].map(|path| fs::read(release.join(path)).ok());
    for (what, change) in [
        ("untouched", (|_| {}) as fn(&Path)),
        ("a changed script", |release| fs::write(release.join("server.js"), "Server").unwrap()),
        ("a longer module", |release| fs::write(release.join("lib/a.js"), "ab").unwrap()),
        ("a missing file", |release| fs::remove_file(release.join("lib/a.js")).unwrap()),
        ("an extra file", |release| fs::write(release.join("lib/b.js"), "b").unwrap()),
        ("an extra directory", |release| fs::create_dir(release.join("new")).unwrap()),
        ("a link to the same bytes", |release| {
            fs::rename(release.join("server.js"), release.with_extension("moved")).unwrap();
            std::os::unix::fs::symlink(release.with_extension("moved"), release.join("server.js")).unwrap();
        }),
        ("a file others can write", |release| {
            fs::set_permissions(release.join("server.js"), fs::Permissions::from_mode(0o666)).unwrap()
        }),
        ("a closed directory", |release| {
            fs::set_permissions(release.join("lib"), fs::Permissions::from_mode(0o700)).unwrap()
        }),
    ] {
        let f = host();
        let p = f.server.manager.plugins.clone();
        admit(&f, &bytes, PluginSource::File, true).unwrap();
        installed(&f, "demo");
        let release = p.root.join("demo").join(&one);
        let (whole, inode) = ((tree(&release), contents(&release)), release.metadata().unwrap().ino());
        change(&release);
        let changed = (tree(&release), contents(&release));
        let state = p.data.join("demo/state.fail-write");
        fs::write(&state, "").unwrap();
        refused(admit(&f, &bytes, PluginSource::File, true));
        fs::remove_file(state).unwrap();
        assert_eq!((tree(&release), contents(&release)), changed, "{what}: put back");
        let admitted = admit(&f, &bytes, PluginSource::File, true).unwrap();
        assert_eq!((tree(&release), contents(&release)), whole, "{what}");
        assert_eq!(release.metadata().unwrap().ino() == inode, what == "untouched", "{what}");
        store::settle(&p, &admitted.stored);
        let left = tree(&p.root.join("demo"))
            .into_iter()
            .filter(|line| line.contains(" d") && !line.contains('/'))
            .count();
        assert_eq!(left, 1, "{what}: the old one is gone");
    }
}

#[test]
fn an_untrusted_staging_directory_stops_what_wanted_it_gone() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let (kept, other) = (archive("demo", "1.0.0", "", &[]), archive("demo", "1.1.0", "", &[]));
    admit(&f, &kept, PluginSource::File, false).unwrap();
    installed(&f, "demo");
    let base = p.root.join("demo");
    let (orphan, staging) = (base.join(dir("1.1.0", &other)), base.join(format!(".new-{}", dir("1.1.0", &other))));
    fs::create_dir(&orphan).unwrap();
    fs::create_dir(&staging).unwrap();
    fs::set_permissions(&staging, fs::Permissions::from_mode(0o775)).unwrap();
    let before = tree(&base);
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(tree(&base), before, "recovery deletes neither");
    assert!(matches!(refused(admit(&f, &other, PluginSource::File, false)), ManageError::Failed { .. }));
    assert_eq!(tree(&base), before, "admission neither replaces nor deletes it");
    assert_eq!(stored(&f, "demo").state, PluginState::Installed);
    fs::set_permissions(&staging, fs::Permissions::from_mode(0o755)).unwrap();
    crate::manage::plugin::recover(&f.server.manager);
    assert!(!orphan.exists() && !staging.exists());
    let data = p.data.join("demo/data");
    fs::write(data.join("theirs"), "x").unwrap();
    fs::set_permissions(&data, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(store::unregister(&p, "demo", true).is_err());
    assert!(data.join("theirs").exists() && stored(&f, "demo").state == PluginState::Installed);
}

#[test]
fn a_leftover_staging_directory_is_replaced_by_the_admitted_package() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[]);
    let staging = p.root.join(format!("demo/.new-{}", dir("1.0.0", &bytes)));
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("planted.js"), "x").unwrap();
    admit(&f, &bytes, PluginSource::File, false).unwrap();
    let one = dir("1.0.0", &bytes);
    assert_eq!(tree(&p.root.join("demo")), [format!("{one} d755"), format!("{one}/plugin.json f644")]);
}

#[test]
fn unpacked_files_are_0644_or_0755() {
    if !in_child("unpacked_files_are_0644_or_0755", "ROKAN_UMASK_CHILD") {
        return;
    }
    crate::umask();
    let f = host();
    let p = f.server.manager.plugins.clone();
    let files = [
        entry("bin/run.sh", true, b"#!/bin/sh\n"),
        entry("bin/sub/data.txt", false, b"x"),
        entry("server.js", false, b""),
    ];
    let bytes = archive("demo", "1.0.0", "", &files);
    admit(&f, &bytes, PluginSource::File, true).unwrap();
    let one = dir("1.0.0", &bytes);
    assert_eq!(
        tree(&p.root),
        [
            "demo d755".into(),
            format!("demo/{one} d755"),
            format!("demo/{one}/bin d755"),
            format!("demo/{one}/bin/run.sh f755"),
            format!("demo/{one}/bin/sub d755"),
            format!("demo/{one}/bin/sub/data.txt f644"),
            format!("demo/{one}/plugin.json f644"),
            format!("demo/{one}/server.js f644"),
        ]
    );
    for line in tree(&p.root) {
        let path = p.root.join(line.split(' ').next().unwrap());
        assert_eq!(path.symlink_metadata().unwrap().uid(), me(), "{line}");
    }
}

#[test]
fn release_dir_checks_every_level_and_stored_names() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[]);
    admit(&f, &bytes, PluginSource::File, false).unwrap();
    let good = stored(&f, "demo").target.unwrap();
    let version = p.root.join(format!("demo/{}", dir("1.0.0", &bytes)));
    let with = |version: &str, sha256: &str| store::StoredRelease {
        version: version.into(),
        sha256: sha256.into(),
        ..good.clone()
    };
    for (id, r) in [
        ("../demo", good.clone()),
        (".demo", good.clone()),
        ("de/mo", good.clone()),
        ("Demo", good.clone()),
        ("x", good.clone()),
        ("a_b", good.clone()),
        ("123", good.clone()),
        ("demo", with("../1.0.0", &good.sha256)),
        ("demo", with("1.0", &good.sha256)),
        ("demo", with("1.0.0", &good.sha256.to_uppercase())),
        ("demo", with("1.0.0", &good.sha256[..63])),
        ("demo", with("1.0.0", &format!("{}/x", &good.sha256[..62]))),
    ] {
        assert_eq!(store::release_dir(&p, id, &r), Err(ManageError::Invalid), "{id} {}", r.sha256);
        if r == good {
            assert_eq!(loaded(&p, id), Err(ManageError::Invalid), "{id}");
        }
    }
    fs::set_permissions(&version, fs::Permissions::from_mode(0o775)).unwrap();
    assert!(store::release_dir(&p, "demo", &good).is_err());
    fs::set_permissions(&version, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(&version, p.root.join("demo/elsewhere")).unwrap();
    symlink("elsewhere", &version).unwrap();
    assert!(store::release_dir(&p, "demo", &good).is_err());
}

fn failed(f: &Fixture, id: &str, state: PluginState, output: &str) {
    let mut s = stored(f, id);
    (s.state, s.step) = (state, Some(PluginStep::Install));
    s.failure = Some(PluginFailure {
        step: PluginStep::Install,
        cause: PluginCause::Script {
            kind: ScriptErrorKind::Fail,
            message: "Port 6379 is taken".into(),
        },
    });
    store::save(&f.server.manager.plugins, &s).unwrap();
    fs::write(f.server.manager.plugins.data.join(id).join("output"), output).unwrap();
}

#[test]
fn list_reports_manifest_files_and_output() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    assert_eq!(store::list(&p).unwrap(), []);
    let files = [entry("server.js", false, b"s"), entry("ui.js", false, b"u"), entry("lib/x.js", false, b"x")];
    let bytes = archive("demo", "1.0.0", "", &files);
    admit(&f, &bytes, PluginSource::Official, true).unwrap();
    admit(&f, &archive("other", "2.0.0", "", &[]), PluginSource::File, false).unwrap();
    installed(&f, "other");
    fs::write(p.data.join("other/output"), "kept").unwrap();
    fs::create_dir_all(p.data.join("leftover/data")).unwrap();
    failed(&f, "demo", PluginState::InstallFailed, "E: Unable to locate package\n");
    let release = PluginRelease {
        version: "1.0.0".into(),
        source: PluginSource::Official,
        sha256: sha(&bytes),
        manifest: manifest("demo", "1.0.0", ""),
        files: BTreeMap::from([("server.js".into(), sha(b"s")), ("ui.js".into(), sha(b"u"))]),
        scripts_ok: true,
        source_version: None,
    };
    let list = store::list(&p).unwrap();
    assert_eq!(list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["demo", "other"]);
    assert_eq!(
        list[0],
        InstalledPlugin {
            id: "demo".into(),
            current: None,
            target: Some(release),
            state: PluginState::InstallFailed,
            step: Some(PluginStep::Install),
            failure: stored(&f, "demo").failure,
            adopted: false,
            added: Vec::new(),
            uninstall: None,
            output: Some("E: Unable to locate package\n".into()),
        }
    );
    assert_eq!((list[1].state, list[1].output.as_deref()), (PluginState::Installed, None));
    let reply = f.ask("manage.plugin_list", "");
    assert_eq!(ManageReply::decode(&reply), Ok(ManageReply::Data { data: list, truncated: false }));
}

#[test]
fn list_drops_every_output_when_the_reply_would_be_too_large() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let noisy = "\u{1}".repeat(64 * 1024);
    for id in ["aa", "bb", "cc", "dd", "ee"] {
        admit(&f, &archive(id, "1.0.0", "", &[]), PluginSource::File, false).unwrap();
        failed(&f, id, PluginState::InstallFailed, &noisy);
    }
    admit(&f, &archive("ff", "1.0.0", "", &[]), PluginSource::File, false).unwrap();
    failed(&f, "ff", PluginState::InstallFailed, "short");
    let list = store::list(&p).unwrap();
    assert_eq!(list.len(), 6);
    assert!(list.iter().all(|i| i.output.is_none() && i.failure.is_some()));
    assert!(ManageReply::Data { data: &list, truncated: false }.encode().is_ok());
}

#[test]
fn restart_marks_interrupted_tasks_failed() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let cases = [
        ("aa", PluginState::Installing, Some(PluginStep::Packages), PluginState::InstallFailed),
        ("bb", PluginState::Updating, Some(PluginStep::Switch), PluginState::UpdateFailed),
        ("cc", PluginState::Uninstalling, Some(PluginStep::RemovePackages), PluginState::UninstallFailed),
        ("dd", PluginState::Installed, None, PluginState::Installed),
    ];
    for (id, state, step, _) in cases {
        admit(&f, &archive(id, "1.0.0", "", &[]), PluginSource::File, false).unwrap();
        installed(&f, id);
        if state != PluginState::Installed {
            admit(&f, &archive(id, "1.1.0", "", &[]), PluginSource::File, false).unwrap();
        }
        let mut s = stored(&f, id);
        (s.state, s.step) = (state, step);
        s.uninstall = (state == PluginState::Uninstalling).then_some(UninstallOptions {
            stop_services: false,
            remove_packages: true,
            remove_data: false,
        });
        store::save(&p, &s).unwrap();
    }
    fs::write(p.data.join(".incoming"), "partial upload").unwrap();
    let staging = p.root.join(format!("aa/.new-1.2.0-{}", "0".repeat(64)));
    fs::create_dir(&staging).unwrap();
    let before: Vec<Stored> = cases.iter().map(|(id, ..)| stored(&f, id)).collect();
    for _ in 0..2 {
        crate::manage::plugin::recover(&f.server.manager);
        for ((id, _, step, after), before) in cases.iter().zip(&before) {
            let s = stored(&f, id);
            let failure = step.map(|step| PluginFailure {
                step,
                cause: PluginCause::Interrupted,
            });
            assert_eq!((s.state, s.step, s.failure.clone()), (*after, *step, failure), "{id}");
            assert_eq!(
                (&s.current, &s.target, &s.uninstall),
                (&before.current, &before.target, &before.uninstall),
                "{id}"
            );
        }
        assert!(!p.data.join(".incoming").exists() && !staging.exists());
    }
}

#[test]
fn recover_deletes_only_what_no_valid_state_names() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let kept = archive("aa", "1.0.0", "", &[]);
    admit(&f, &kept, PluginSource::File, false).unwrap();
    installed(&f, "aa");
    let base = p.root.join("aa");
    let hash = &"0123456789abcdef".repeat(4);
    let upper = hash.to_uppercase();
    for name in [format!("1.1.0-{hash}"), format!(".new-1.0.0-{hash}")] {
        fs::create_dir(base.join(&name)).unwrap();
        fs::write(base.join(name).join("plugin.json"), "{}").unwrap();
    }
    let untrusted = base.join(format!("1.2.0-{hash}"));
    fs::create_dir(&untrusted).unwrap();
    fs::set_permissions(&untrusted, fs::Permissions::from_mode(0o775)).unwrap();
    for odd in [
        ".new-x",
        "1.0-0123",
        "notes",
        "1.0.0-0123",
        ".1.0.0.old",
        "1.0.0-0123456789abcdef",
        &format!("1.0.0-{upper}"),
    ] {
        fs::create_dir(base.join(odd)).unwrap();
    }
    let odd_tree = tree(&base);
    admit(&f, &archive("bb", "1.0.0", "", &[]), PluginSource::File, false).unwrap();
    for name in [format!("2.0.0-{hash}"), format!(".new-2.0.0-{hash}")] {
        fs::create_dir(p.root.join("bb").join(name)).unwrap();
    }
    fs::write(p.data.join("bb/state.json"), r#"{"format":1,"id":"bb""#).unwrap();
    let damaged = tree(&p.root.join("bb"));
    fs::create_dir_all(p.root.join(format!("cc/1.0.0-{hash}"))).unwrap();
    fs::create_dir_all(p.root.join(format!("Not_an_id/1.0.0-{hash}"))).unwrap();
    let mut missing = archive("dd", "1.0.0", "", &[]);
    admit(&f, &missing, PluginSource::File, false).unwrap();
    installed(&f, "dd");
    fs::remove_dir_all(p.root.join("dd").join(dir("1.0.0", &missing))).unwrap();
    missing = archive("dd", "1.1.0", "", &[]);
    fs::create_dir_all(p.root.join("dd").join(dir("1.1.0", &missing))).unwrap();
    fs::create_dir_all(p.root.join(format!("dd/.new-1.1.0-{hash}"))).unwrap();
    let unreadable = tree(&p.root.join("dd"));
    fs::set_permissions(&p.root, fs::Permissions::from_mode(0o775)).unwrap();
    let all = tree(&p.root);
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(tree(&p.root), all, "an untrusted root is not entered");
    fs::set_permissions(&p.root, fs::Permissions::from_mode(0o755)).unwrap();
    for _ in 0..2 {
        crate::manage::plugin::recover(&f.server.manager);
        let one = dir("1.0.0", &kept);
        let expected: Vec<String> = odd_tree
            .iter()
            .filter(|line| !line.contains(hash.as_str()) || line.contains(&upper) || line.starts_with("1.2.0-"))
            .cloned()
            .collect();
        assert_eq!(tree(&base), expected);
        assert!(expected.iter().any(|line| line.starts_with(&one)));
        assert!(untrusted.exists(), "a directory that fails the check is not deleted");
        assert_eq!(tree(&p.root.join("bb")), damaged);
        assert_eq!(tree(&p.root.join("cc")), [format!("1.0.0-{hash} d755")], "no registration, nothing deleted");
        assert_eq!(tree(&p.root.join("dd")), unreadable, "a registration naming a missing release is damaged");
        assert!(p.root.join(format!("Not_an_id/1.0.0-{hash}")).exists());
    }
}

#[test]
fn audit_rotates_at_one_mebibyte_and_never_records_args() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let alice = caller(&f, 1001);
    let entry = |event, script, result| audit::Entry {
        caller: &alice,
        id: "redis",
        version: "1.0.0",
        sha256: "ab12",
        event,
        script,
        result,
    };
    audit::append(&p, &entry("action", "actions.set_password", "ok"));
    let log = p.data.join("audit.log");
    let text = fs::read_to_string(&log).unwrap();
    let line: Value = serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap();
    let at = line["at"].as_u64().unwrap();
    assert!(at.abs_diff(crate::now()) < 60);
    assert_eq!(
        text,
        format!(
            r#"{{"at":{at},"uid":1001,"user":"alice","id":"redis","version":"1.0.0","sha256":"ab12","event":"action","script":"actions.set_password","result":"ok"}}"#
        ) + "\n"
    );
    assert_eq!(log.metadata().unwrap().mode() & 0o777, 0o600);
    fs::write(&log, "x".repeat((1 << 20) - 1)).unwrap();
    audit::append(&p, &entry("install", "install", "fail"));
    assert!(!p.data.join("audit.log.1").exists());
    audit::append(&p, &entry("uninstall", "packages", "locked"));
    let old = fs::read_to_string(p.data.join("audit.log.1")).unwrap();
    assert!(
        old.starts_with(&"x".repeat((1 << 20) - 1))
            && old.ends_with(
                r#""event":"install","script":"install","result":"fail"}
"#
            )
    );
    let current = fs::read_to_string(&log).unwrap();
    assert_eq!(current.lines().count(), 1);
    assert!(current.contains(r#""event":"uninstall","script":"packages","result":"locked""#));
    fs::remove_file(&log).unwrap();
    fs::create_dir(&log).unwrap();
    audit::append(&p, &entry("cancel", "install", "cancelled"));
}

#[test]
fn a_failed_registration_leaves_no_trace() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let old = archive("demo", "1.0.0", "", &[entry("server.js", false, b"old")]);
    admit(&f, &old, PluginSource::File, true).unwrap();
    installed(&f, "demo");
    let (files, state) = (tree(&p.root), fs::read(p.data.join("demo/state.json")).unwrap());
    let new = archive("demo", "1.0.0", "", &[entry("server.js", false, b"new"), entry("lib/a.js", false, b"a")]);
    for marker in [p.root.join("demo/1.0.fail-sync"), p.data.join("demo/state.fail-sync")] {
        fs::write(&marker, "").unwrap();
        assert!(admit(&f, &new, PluginSource::File, true).is_err());
        fs::remove_file(&marker).unwrap();
        assert_eq!(fs::read(p.data.join("demo/state.json")).unwrap(), state, "{}", marker.display());
        if marker.ends_with("state.fail-sync") {
            assert_ne!(tree(&p.root), files, "the state may name the new directory, so it stays");
            crate::manage::plugin::recover(&f.server.manager);
        }
        assert_eq!(tree(&p.root), files, "{}", marker.display());
        assert!(!p.data.join(".incoming").exists());
        assert_eq!(
            fs::read(release_dir(&f, "demo", &stored(&f, "demo").current.unwrap()).join("server.js")).unwrap(),
            b"old"
        );
    }
}

#[test]
fn a_failed_first_registration_leaves_no_trace() {
    if !in_child("a_failed_first_registration_leaves_no_trace", "ROKAN_SHORT_STATE") {
        return;
    }
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[]);
    let limit = bytes.len().max(manifest("demo", "1.0.0", "").len()) as u64 + 1;
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(
            libc::setrlimit(
                libc::RLIMIT_FSIZE,
                &libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit
                }
            ),
            0
        );
    }
    let error = refused(admit(&f, &bytes, PluginSource::File, false));
    assert!(matches!(error, ManageError::Failed { .. }), "{error:?}");
    assert_eq!((tree(&p.root), tree(&p.data)), (Vec::<String>::new(), Vec::<String>::new()));
}

#[test]
fn a_failed_unpack_leaves_no_trace() {
    if !in_child("a_failed_unpack_leaves_no_trace", "ROKAN_SHORT_FILE") {
        return;
    }
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[entry("big", false, &[0; 64 * 1024])]);
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(
            libc::setrlimit(
                libc::RLIMIT_FSIZE,
                &libc::rlimit {
                    rlim_cur: 4096,
                    rlim_max: 4096
                }
            ),
            0
        );
    }
    let error = refused(admit(&f, &bytes, PluginSource::File, false));
    assert!(matches!(error, ManageError::Failed { .. }), "{error:?}");
    assert_eq!((tree(&p.root), tree(&p.data)), (Vec::<String>::new(), Vec::<String>::new()));
}

fn release_of(version: &str, source: PluginSource, sha: char, files: &[(&str, char)], scripts_ok: bool) -> store::StoredRelease {
    store::StoredRelease {
        version: version.into(),
        source,
        sha256: sha.to_string().repeat(64),
        files: files.iter().map(|(name, c)| (name.to_string(), c.to_string().repeat(64))).collect(),
        scripts_ok,
        source_version: None,
    }
}

#[test]
fn state_json_is_fixed_text() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let s = Stored {
        format: 1,
        id: "redis".into(),
        current: Some(release_of("1.0.0", PluginSource::Official, 'a', &[("server.js", 'b')], true)),
        target: Some(store::StoredRelease {
            source_version: Some("8.10".into()),
            ..release_of("1.1.0", PluginSource::File, 'c', &[("ui.js", 'e')], false)
        }),
        state: PluginState::UninstallFailed,
        step: Some(PluginStep::StopServices),
        failure: Some(PluginFailure {
            step: PluginStep::StopServices,
            cause: PluginCause::Service {
                unit: "redis-server.service".into(),
                message: "Job failed".into(),
            },
        }),
        adopted: Some(true),
        added: vec!["redis-server".into()],
        uninstall: Some(UninstallOptions {
            stop_services: true,
            remove_packages: false,
            remove_data: true,
        }),
    };
    store::save(&p, &s).unwrap();
    let (a, b, c, e) = ("a".repeat(64), "b".repeat(64), "c".repeat(64), "e".repeat(64));
    assert_eq!(
        fs::read_to_string(p.data.join("redis/state.json")).unwrap(),
        format!(
            concat!(
                r#"{{"format":1,"id":"redis","#,
                r#""current":{{"version":"1.0.0","source":"official","sha256":"{a}","files":{{"server.js":"{b}"}},"scripts_ok":true,"source_version":null}},"#,
                r#""target":{{"version":"1.1.0","source":"file","sha256":"{c}","files":{{"ui.js":"{e}"}},"scripts_ok":false,"source_version":"8.10"}},"#,
                r#""state":"uninstall_failed","step":"stop_services","#,
                r#""failure":{{"step":"stop_services","cause":{{"cause":"service","unit":"redis-server.service","message":"Job failed"}}}},"#,
                r#""adopted":true,"added":["redis-server"],"#,
                r#""uninstall":{{"stop_services":true,"remove_packages":false,"remove_data":true}}}}"#
            ),
            a = a,
            b = b,
            c = c,
            e = e
        )
    );
    assert_eq!(loaded(&p, "redis"), Err(damaged()), "a release directory is missing");
    for r in [&s.current, &s.target].into_iter().flatten() {
        plant(&p, "redis", r);
    }
    assert_eq!(loaded(&p, "redis").unwrap(), Some(s));
}

#[test]
fn a_state_of_agent_0_1_0_is_read_and_loses_nothing() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let current = release_of("1.0.2", PluginSource::Official, 'a', &[("server.js", 'b')], true);
    plant(&p, "redis", &current);
    let old = json!({
        "format": 1, "id": "redis",
        "current": {
            "version": "1.0.2", "source": "official", "sha256": "a".repeat(64), "files": {"server.js": "b".repeat(64)}, "scripts_ok": true
        },
        "target": null, "state": "installed", "step": null, "failure": null, "adopted": false, "added": ["redis-server"], "uninstall": null
    });
    fs::create_dir_all(p.data.join("redis")).unwrap();
    fs::set_permissions(p.data.join("redis"), fs::Permissions::from_mode(0o700)).unwrap();
    let path = p.data.join("redis/state.json");
    fs::write(&path, old.to_string()).unwrap();
    let read = stored(&f, "redis");
    assert_eq!(
        (read.current.as_ref(), read.added.as_slice()),
        (Some(&current), &["redis-server".to_owned()][..])
    );
    assert_eq!(store::list(&p).unwrap()[0].current.as_ref().unwrap().source_version, None);
    store::save(&p, &read).unwrap();
    let mut written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(written["current"].as_object_mut().unwrap().remove("source_version"), Some(Value::Null));
    assert_eq!(written, old);
}

#[test]
fn load_and_save_hold_one_set_of_state_rules() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let good = Stored {
        format: 1,
        id: "demo".into(),
        current: Some(release_of("1.0.0", PluginSource::File, 'a', &[("server.js", 'b')], true)),
        target: None,
        state: PluginState::Installed,
        step: None,
        failure: None,
        adopted: Some(false),
        added: vec!["redis-server".into()],
        uninstall: None,
    };
    type Case = (&'static str, fn(&mut Stored), &'static str);
    let cases: Vec<Case> = vec![
        ("format 2", |s| s.format = 2, "unknown format"),
        ("bad version", |s| s.current.as_mut().unwrap().version = "1.0".into(), "a release is not valid"),
        (
            "upper-case hash",
            |s| s.current.as_mut().unwrap().sha256 = "A".repeat(64),
            "a release is not valid",
        ),
        ("short hash", |s| s.current.as_mut().unwrap().sha256 = "a".repeat(63), "a release is not valid"),
        (
            "other file",
            |s| {
                s.current.as_mut().unwrap().files.insert("lib/x.js".into(), "a".repeat(64));
            },
            "a release is not valid",
        ),
        (
            "bad file hash",
            |s| {
                s.current.as_mut().unwrap().files.insert("ui.js".into(), "xyz".into());
            },
            "a release is not valid",
        ),
        ("option as package", |s| s.added = vec!["-oRemoveAll".into()], "a package name is not valid"),
        ("removal as package", |s| s.added = vec!["nginx-".into()], "a package name is not valid"),
        ("damaged stored", |s| s.state = PluginState::Damaged, "damaged is not a stored state"),
        ("installed with a target", |s| s.target = s.current.clone(), "the fields do not fit the state"),
        (
            "installed with a step",
            |s| s.step = Some(PluginStep::Install),
            "the fields do not fit the state",
        ),
        ("installed without current", |s| s.current = None, "the fields do not fit the state"),
        (
            "installed with a failure",
            |s| {
                s.failure = Some(PluginFailure {
                    step: PluginStep::Install,
                    cause: PluginCause::Interrupted,
                })
            },
            "the fields do not fit the state",
        ),
        (
            "installed with options",
            |s| {
                s.uninstall = Some(UninstallOptions {
                    stop_services: false,
                    remove_packages: false,
                    remove_data: false,
                })
            },
            "the fields do not fit the state",
        ),
        (
            "installing without target",
            |s| (s.state, s.step) = (PluginState::Installing, Some(PluginStep::Prepare)),
            "the fields do not fit the state",
        ),
        (
            "installing without step",
            |s| (s.state, s.target) = (PluginState::Installing, s.current.clone()),
            "the fields do not fit the state",
        ),
        (
            "updating without current",
            |s| (s.state, s.step, s.target, s.current) = (PluginState::Updating, Some(PluginStep::Prepare), s.current.clone(), None),
            "the fields do not fit the state",
        ),
        (
            "uninstalling without options",
            |s| (s.state, s.step) = (PluginState::Uninstalling, Some(PluginStep::Uninstall)),
            "the fields do not fit the state",
        ),
        (
            "failed without failure",
            |s| (s.state, s.step, s.target) = (PluginState::InstallFailed, Some(PluginStep::Install), s.current.clone()),
            "the fields do not fit the state",
        ),
        (
            "installing at an uninstall step",
            |s| (s.state, s.step, s.target) = (PluginState::Installing, Some(PluginStep::RemovePackages), s.current.clone()),
            "the step does not fit the state",
        ),
        (
            "updating at the action step",
            |s| (s.state, s.step, s.target) = (PluginState::Updating, Some(PluginStep::Action), s.current.clone()),
            "the step does not fit the state",
        ),
        (
            "uninstalling at an install step",
            |s| {
                (s.state, s.step) = (PluginState::Uninstalling, Some(PluginStep::Prepare));
                s.uninstall = Some(UninstallOptions {
                    stop_services: false,
                    remove_packages: false,
                    remove_data: false,
                });
            },
            "the step does not fit the state",
        ),
        (
            "failed at another task's step",
            |s| {
                (s.state, s.step, s.target) = (PluginState::InstallFailed, Some(PluginStep::Switch), s.current.clone());
                s.failure = Some(PluginFailure {
                    step: PluginStep::Switch,
                    cause: PluginCause::Interrupted,
                });
            },
            "the step does not fit the state",
        ),
        (
            "stopping services nobody asked to stop",
            |s| {
                (s.state, s.step) = (PluginState::Uninstalling, Some(PluginStep::StopServices));
                s.uninstall = Some(UninstallOptions {
                    stop_services: false,
                    remove_packages: true,
                    remove_data: true,
                });
            },
            "the step contradicts the uninstall options",
        ),
        (
            "removing packages nobody asked to remove",
            |s| {
                (s.state, s.step) = (PluginState::UninstallFailed, Some(PluginStep::RemovePackages));
                s.uninstall = Some(UninstallOptions {
                    stop_services: true,
                    remove_packages: false,
                    remove_data: true,
                });
                s.failure = Some(PluginFailure {
                    step: PluginStep::RemovePackages,
                    cause: PluginCause::Interrupted,
                });
            },
            "the step contradicts the uninstall options",
        ),
        (
            "scripts not confirmed",
            |s| s.current.as_mut().unwrap().scripts_ok = false,
            "a release is not valid",
        ),
        (
            "failure at another step",
            |s| {
                (s.state, s.step, s.target) = (PluginState::InstallFailed, Some(PluginStep::Install), s.current.clone());
                s.failure = Some(PluginFailure {
                    step: PluginStep::Packages,
                    cause: PluginCause::Interrupted,
                });
            },
            "the fields do not fit the state",
        ),
    ];
    store::save(&p, &good).unwrap();
    plant(&p, "demo", good.current.as_ref().unwrap());
    let state = p.data.join("demo/state.json");
    for (what, change, reason) in cases {
        let mut bad = good.clone();
        change(&mut bad);
        let error = store::save(&p, &bad).unwrap_err();
        assert_eq!(
            error,
            ManageError::Failed {
                message: format!("the plugin state is not valid: {reason}")
            },
            "{what}"
        );
        assert_eq!(loaded(&p, "demo").unwrap().as_ref(), Some(&good), "{what}: save wrote nothing");
        fs::write(&state, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert_eq!(loaded(&p, "demo"), Err(damaged()), "{what}");
        assert_eq!(store::list(&p).unwrap()[0].output, Some(format!("state.json: {reason}")), "{what}");
        store::save(&p, &good).unwrap();
    }
    let mut other = good.clone();
    other.id = "Demo".into();
    assert!(matches!(store::save(&p, &other), Err(ManageError::Failed { .. })));
    other.id = "other".into();
    fs::write(&state, serde_json::to_vec(&other).unwrap()).unwrap();
    assert_eq!(store::list(&p).unwrap()[0].output.as_deref(), Some("state.json: it names another plugin"));
}

#[test]
fn failure_messages_are_cut_and_states_are_bounded() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[]);
    admit(&f, &bytes, PluginSource::File, false).unwrap();
    let mut s = stored(&f, "demo");
    s.state = PluginState::InstallFailed;
    let message = format!("x{}", "é".repeat(2000));
    s.failure = Some(PluginFailure {
        step: PluginStep::Prepare,
        cause: PluginCause::Script {
            kind: ScriptErrorKind::Fail,
            message: message.clone(),
        },
    });
    store::save(&p, &s).unwrap();
    let Some(PluginCause::Script { message: kept, .. }) = stored(&f, "demo").failure.map(|f| f.cause) else {
        panic!()
    };
    assert!(kept.len() <= 2048 && kept.len() > 2040, "{}", kept.len());
    assert_eq!(format!("{}…", &message[..kept.len() - '…'.len_utf8()]), kept);
    let mut big = stored(&f, "demo");
    big.added = (0..120_000).map(|i| format!("p{i}")).collect();
    assert_eq!(
        store::save(&p, &big),
        Err(ManageError::Failed {
            message: "the plugin state is not valid: larger than 1 MiB".into()
        })
    );
    let state = p.data.join("demo/state.json");
    let text = fs::read_to_string(&state).unwrap();
    for (size, loads) in [(1 << 20, true), ((1 << 20) + 1, false)] {
        fs::write(&state, text.clone() + &" ".repeat(size - text.len())).unwrap();
        assert_eq!(loaded(&p, "demo").is_ok(), loads, "{size}");
    }
    let long = text.replace(&kept, &format!("{kept}x"));
    fs::write(&state, &long).unwrap();
    assert!(loaded(&p, "demo").is_err());
    fs::write(p.data.join("demo/real.json"), &text).unwrap();
    fs::remove_file(&state).unwrap();
    symlink("real.json", &state).unwrap();
    assert!(loaded(&p, "demo").is_err());
}

#[test]
fn list_shows_damaged_plugins_beside_every_healthy_one() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let mut bytes = BTreeMap::new();
    for id in ["aa", "bb", "cc", "dd", "ee"] {
        let package = archive(id, "1.0.0", "", &[]);
        admit(&f, &package, PluginSource::File, false).unwrap();
        installed(&f, id);
        bytes.insert(id, package);
    }
    let update = archive("ee", "1.1.0", "", &[]);
    admit(&f, &update, PluginSource::File, false).unwrap();
    fs::remove_dir_all(p.root.join("ee").join(dir("1.1.0", &update))).unwrap();
    fs::write(p.data.join("bb/state.json"), r#"{"format":1,"id":"bb""#).unwrap();
    fs::remove_dir_all(p.root.join("cc").join(dir("1.0.0", &bytes["cc"]))).unwrap();
    fs::write(p.root.join("dd").join(dir("1.0.0", &bytes["dd"])).join("plugin.json"), r#"{"id":"dd"}"#).unwrap();
    fs::create_dir_all(p.data.join("Not_an_id")).unwrap();
    let list = store::list(&p).unwrap();
    let damaged = |id: &str, reason: String| InstalledPlugin {
        id: id.into(),
        current: None,
        target: None,
        state: PluginState::Damaged,
        step: None,
        failure: None,
        adopted: false,
        added: Vec::new(),
        uninstall: None,
        output: Some(reason),
    };
    assert_eq!(list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["aa", "bb", "cc", "dd", "ee"]);
    assert_eq!(
        (list[0].state, list[0].current.as_ref().map(|r| r.version.as_str())),
        (PluginState::Installed, Some("1.0.0"))
    );
    assert_eq!(list[1], damaged("bb", "state.json: EOF while parsing an object at line 1 column 21".into()));
    assert_eq!(list[2], damaged("cc", "1.0.0: package directory: not_found".into()));
    assert_eq!(list[3], damaged("dd", "1.0.0: plugin.json is damaged".into()));
    assert_eq!(list[4], damaged("ee", "1.1.0: package directory: not_found".into()));
    assert_eq!(
        ManageReply::decode(&f.ask("manage.plugin_list", "")),
        Ok(ManageReply::Data { data: list, truncated: false })
    );
}

#[test]
fn the_upload_copy_is_private_bounded_and_new() {
    let dir = tempfile::tempdir().unwrap();
    for (len, kept) in [
        (package::MAX_ARCHIVE, package::MAX_ARCHIVE),
        (package::MAX_ARCHIVE + 1, package::MAX_ARCHIVE + 1),
        (package::MAX_ARCHIVE + 2, package::MAX_ARCHIVE + 1),
    ] {
        let path = dir.path().join(format!("copy-{len}"));
        let bytes = store::copy(std::io::repeat(7).take(len), &path).unwrap();
        let meta = path.metadata().unwrap();
        assert_eq!((bytes.len() as u64, meta.len(), meta.mode() & 0o777), (kept, kept, 0o600), "{len}");
    }
    let (file, link) = (dir.path().join("file"), dir.path().join("link"));
    fs::write(&file, "kept").unwrap();
    symlink(&file, &link).unwrap();
    for path in [&file, &link] {
        assert!(store::copy(&b"new"[..], path).is_err(), "{}", path.display());
    }
    assert_eq!(fs::read(&file).unwrap(), b"kept");
}

#[test]
fn unpacking_never_reuses_or_follows_an_existing_path() {
    let dir = tempfile::tempdir().unwrap();
    let (file, link, sub, outside) = (
        dir.path().join("file"),
        dir.path().join("link"),
        dir.path().join("sub"),
        dir.path().join("outside"),
    );
    fs::write(&file, "kept").unwrap();
    symlink(&outside, &link).unwrap();
    fs::create_dir(&sub).unwrap();
    for path in [&file, &link] {
        assert!(store::write_file(path, false, b"new").is_err(), "{}", path.display());
    }
    assert!(!outside.exists() && fs::read(&file).unwrap() == b"kept");
    let dir_link = dir.path().join("dir-link");
    symlink(&sub, &dir_link).unwrap();
    for path in [&sub, &dir_link, &file] {
        assert!(store::make_dir(path).is_err(), "{}", path.display());
    }
}

#[test]
fn opening_a_terminal_never_makes_it_the_controlling_terminal() {
    if !in_child("opening_a_terminal_never_makes_it_the_controlling_terminal", "ROKAN_NO_CTTY") {
        return;
    }
    let slave = unsafe {
        assert!(libc::setsid() > 0);
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        assert!(master >= 0 && libc::grantpt(master) == 0 && libc::unlockpt(master) == 0);
        PathBuf::from(std::ffi::CStr::from_ptr(libc::ptsname(master)).to_str().unwrap())
    };
    let meta = slave.metadata().unwrap();
    assert!(crate::upgrade::source(&slave, meta.uid(), package::MAX_ARCHIVE).is_err());
    let tty = unsafe { libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR | libc::O_NOCTTY) };
    assert!(tty < 0, "the terminal became the controlling terminal");
}

#[test]
fn audit_appends_are_serialised_and_survive_a_failed_rotation() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let alice = caller(&f, 1001);
    let entry = |event| audit::Entry {
        caller: &alice,
        id: "redis",
        version: "1.0.0",
        sha256: "ab12",
        event,
        script: "install",
        result: "ok",
    };
    fs::create_dir_all(&p.data).unwrap();
    let (log, old) = (p.data.join("audit.log"), p.data.join("audit.log.1"));
    let filler = "x".repeat((1 << 20) - 1);
    for round in 0..20 {
        fs::write(&log, &filler).unwrap();
        let _ = fs::remove_file(&old);
        let barrier = std::sync::Barrier::new(16);
        std::thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| {
                    barrier.wait();
                    audit::append(&p, &entry("install"));
                });
            }
        });
        let (rotated, current) = (fs::read_to_string(&old).unwrap(), fs::read_to_string(&log).unwrap());
        assert!(rotated.starts_with(&filler), "round {round}");
        assert_eq!(rotated.lines().count() + current.lines().count(), 16, "round {round}");
    }
    fs::write(&log, &filler).unwrap();
    fs::remove_file(&old).unwrap();
    fs::create_dir(&old).unwrap();
    audit::append(&p, &entry("install"));
    audit::append(&p, &entry("retry"));
    assert!(
        fs::read_to_string(&log)
            .unwrap()
            .ends_with("\"event\":\"retry\",\"script\":\"install\",\"result\":\"ok\"}\n")
    );
}

#[test]
fn a_damaged_registration_is_damaged_everywhere() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let first = archive("aa", "1.0.0", "", &[]);
    admit(&f, &first, PluginSource::File, false).unwrap();
    installed(&f, "aa");
    let update = archive("bb", "1.1.0", "", &[]);
    admit(&f, &archive("bb", "1.0.0", "", &[]), PluginSource::File, false).unwrap();
    installed(&f, "bb");
    admit(&f, &update, PluginSource::File, false).unwrap();
    fs::remove_file(p.root.join("aa").join(dir("1.0.0", &first)).join("plugin.json")).unwrap();
    fs::remove_dir_all(p.root.join("bb").join(dir("1.1.0", &update))).unwrap();
    let leftover = p.root.join("aa").join(dir("0.9.0", &first));
    fs::create_dir(&leftover).unwrap();
    let states = |p: &Plugins| ["aa", "bb"].map(|id| fs::read(p.data.join(id).join("state.json")).unwrap());
    let (root, before) = (tree(&p.root), states(&p));
    for id in ["aa", "bb"] {
        assert_eq!(loaded(&p, id), Err(damaged()), "{id}");
        assert_eq!(refused(admit(&f, &archive(id, "1.2.0", "", &[]), PluginSource::File, false)), damaged(), "{id}");
    }
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(
        (tree(&p.root), states(&p)),
        (root, before),
        "recovery changes nothing of a damaged registration"
    );
    assert!(store::list(&p).unwrap().iter().all(|plugin| plugin.state == PluginState::Damaged));
}

#[test]
fn recovery_deletes_nothing_when_the_data_directory_is_not_the_one_in_use() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    admit(&f, &archive("aa", "1.0.0", "", &[]), PluginSource::File, false).unwrap();
    installed(&f, "aa");
    let root = tree(&p.root);
    let real = p.data.with_file_name("plugins.mounted");
    fs::rename(&p.data, &real).unwrap();
    fs::create_dir(&p.data).unwrap();
    fs::set_permissions(&p.data, fs::Permissions::from_mode(0o700)).unwrap();
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(tree(&p.root), root, "an empty data directory names nothing, so nothing is deleted");
    fs::remove_dir(&p.data).unwrap();
    fs::write(real.join(".incoming"), "upload").unwrap();
    symlink(&real, &p.data).unwrap();
    crate::manage::plugin::recover(&f.server.manager);
    assert!(real.join(".incoming").exists(), "a data directory reached through a link is not trusted");
    assert_eq!(tree(&p.root), root);
    fs::remove_file(&p.data).unwrap();
    fs::rename(&real, &p.data).unwrap();
    fs::create_dir(p.root.join("aa").join(format!("0.9.0-{}", "0".repeat(64)))).unwrap();
    let root = tree(&p.root);
    fs::rename(p.data.join("aa"), p.data.join("aa.real")).unwrap();
    symlink("aa.real", p.data.join("aa")).unwrap();
    assert_eq!(loaded(&p, "aa"), Err(damaged()), "a plugin's data directory reached through a link");
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(tree(&p.root), root);
}

#[test]
fn a_release_is_named_by_its_whole_hash() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    let bytes = archive("demo", "1.0.0", "", &[entry("server.js", false, b"real")]);
    let short = p.root.join(format!("demo/1.0.0-{}", &sha(&bytes)[..16]));
    fs::create_dir_all(&short).unwrap();
    fs::write(short.join("plugin.json"), manifest("demo", "1.0.0", "")).unwrap();
    fs::write(short.join("server.js"), "planted").unwrap();
    let target = admit(&f, &bytes, PluginSource::File, true).unwrap().stored.target.unwrap();
    let dir = release_dir(&f, "demo", &target);
    assert_eq!(dir.file_name().unwrap().to_str().unwrap(), format!("1.0.0-{}", sha(&bytes)));
    assert_eq!(fs::read(dir.join("server.js")).unwrap(), b"real");
}

#[test]
fn a_damaged_reason_is_one_short_line() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    fs::create_dir_all(p.data.join("aa")).unwrap();
    let field = format!("x\\n{}", "y".repeat(400));
    fs::write(p.data.join("aa/state.json"), format!(r#"{{"{field}":1}}"#)).unwrap();
    let reason = store::list(&p).unwrap()[0].output.clone().unwrap();
    assert!(
        reason.len() <= 200 && !reason.contains(char::is_control) && reason.starts_with("state.json: unknown field"),
        "{reason:?}"
    );
}

#[test]
fn an_unreadable_directory_entry_hides_nothing_else() {
    let f = host();
    let p = f.server.manager.plugins.clone();
    admit(&f, &archive("aa", "1.0.0", "", &[]), PluginSource::File, false).unwrap();
    let mut s = stored(&f, "aa");
    s.step = Some(PluginStep::Install);
    store::save(&p, &s).unwrap();
    fs::create_dir(p.data.join("ab.fail-entry")).unwrap();
    fs::create_dir(p.root.join("ab.fail-entry")).unwrap();
    assert_eq!(store::list(&p).unwrap().iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["aa"]);
    crate::manage::plugin::recover(&f.server.manager);
    assert_eq!(stored(&f, "aa").state, PluginState::InstallFailed);
}
