//! The plugin long task through the management requests, against a fake engine, a fake systemctl and the fake package
//! managers of `plugin_packages`. The engine records each request in `calls`, logs `started <function>`, then: with
//! `js-hang-<function>` it starts a background sleep, writes both pids to `pids`, marks `js-hanging-<function>` and
//! waits while the hang file exists; with `js-timeout-<function>` it reports a timeout; with `js-fail-<function>` it fails
//! with that file's text; with
//! `js-answer-<function>` it returns that file's JSON; otherwise it logs `ran <function>` and succeeds. systemctl
//! records its arguments in `args`, marks `enabling-<unit>` and waits while `hold-enable-<unit>` exists before it enables one,
//! answers `not-found` for a unit with a `gone-<unit>` file, fails to stop one with a
//! `stuck-<unit>` file, and marks `showing-<unit>` and waits while `hold-show-<unit>` exists before it answers `show`. The demo
//! plugin has packages `redis-server` and `redis-tools`, fixed services `a.service` and `b.service` and, between them,
//! services from its query `units`; logs from its query `files`; and the actions `flush` and `backup` (long).
use super::plugin_packages::FAKE;
use super::*;
use crate::manage::plugin::Plugins;
use crate::manage::plugin::store;
use rokan_collect::plugins::*;
use rokan_plugin_core::package::{self, Entry};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const ENGINE: &str = r#"
D='@DIR@'
req=$(cat)
printf '%s\n' "$req" >> "$D/calls"
fn=$(printf '%s' "$req" | sed 's/.*"function":"\([^"]*\)".*/\1/')
printf '{"log":"started %s"}\n' "$fn"
if [ -e "$D/js-hang-$fn" ]; then
    /bin/sleep 60 &
    echo "$$ $!" > "$D/pids"
    : > "$D/js-hanging-$fn"
    while [ -e "$D/js-hang-$fn" ]; do /bin/sleep 0.03; done
    kill $!
fi
if [ -e "$D/js-log-$fn" ]; then printf '{"log":"%s"}\n' "$(cat "$D/js-log-$fn")"; fi
if [ -e "$D/js-timeout-$fn" ]; then printf '{"error":{"kind":"timeout","message":"too slow"}}\n'; exit 0; fi
if [ -e "$D/js-fail-$fn" ]; then printf '{"error":{"kind":"fail","message":"%s"}}\n' "$(cat "$D/js-fail-$fn")"; exit 0; fi
if [ -e "$D/js-answer-$fn" ]; then printf '{"ok":'; cat "$D/js-answer-$fn"; printf '}\n'; exit 0; fi
printf '{"log":"ran %s"}\n' "$fn"
printf '{"ok":null}\n'"#;

const SYSTEMCTL: &str = r#"
echo "systemctl $*" >> "$PATH/args"
case "$1" in
enable)
    : > "$PATH/enabling-$3"
    while [ -e "$PATH/hold-enable-$3" ]; do /bin/sleep 0.03; done ;;
show)
    : > "$PATH/showing-$5"
    while [ -e "$PATH/hold-show-$5" ]; do /bin/sleep 0.03; done
    if [ -e "$PATH/gone-$5" ]; then echo not-found; else echo loaded; fi ;;
disable) [ ! -e "$PATH/stuck-$3" ] || { echo "Failed to stop $3" >&2; exit 1; } ;;
esac"#;

pub(super) fn manifest(id: &str, version: &str) -> String {
    let text = |en: &str| json!({ "en": en });
    let column = |id: &str, chars: Option<&str>, max: u32| match chars {
        Some(chars) => json!({ "id": id, "label": text(id), "chars": chars, "max": max }),
        None => json!({ "id": id, "label": text(id) }),
    };
    let password = json!([{ "id": "password", "label": text("Password"), "kind": "secret", "min": 1, "max": 64 }]);
    json!({
        "api": 1, "id": id, "version": version, "name": text("Demo"), "summary": text("Demo"), "author": "Rokan",
        "agent": "0.1.0",
        "packages": { "apt": ["redis-server", "redis-tools"] },
        "services": [{ "unit": "a.service" }, { "from": "units" }, { "unit": "b.service" }],
        "logs": [{ "from": "files" }],
        "queries": [
            { "id": "units", "label": text("Units"), "columns": [column("name", Some("a-z0-9.@_:-"), 64)] },
            { "id": "files", "label": text("Files"), "columns": [column("name", Some("a-z0-9./@_:+-"), 128)] },
            {
                "id": "big", "label": text("Big"),
                "columns": [column("name", Some("a-z0-9"), 16), column("a", None, 0), column("b", None, 0)]
            }
        ],
        "actions": [
            { "id": "flush", "label": text("Flush"), "fields": password },
            { "id": "backup", "label": text("Backup"), "long": true, "fields": password }
        ]
    })
    .to_string()
}

pub(super) fn archive(id: &str, version: &str) -> Vec<u8> {
    scripted_archive(&manifest(id, version))
}

pub(super) fn scripted_archive(json: &str) -> Vec<u8> {
    package::write(
        json.as_bytes(),
        &[Entry {
            path: "server.js".into(),
            executable: false,
            data: b"export function install() {}".to_vec(),
        }],
    )
}

pub(super) fn without_scripts(id: &str, version: &str) -> Vec<u8> {
    package::write(manifest(id, version).as_bytes(), &[])
}

pub(super) fn host() -> Fixture {
    let mut f = Fixture::new();
    for name in ["apt-get", "apt-cache", "dpkg", "dpkg-query"] {
        fake(&f.dir, name, FAKE);
    }
    fake(&f.dir, "systemctl", SYSTEMCTL);
    fake(&f.dir, "engine", &ENGINE.replace("@DIR@", f.dir.path().to_str().unwrap()));
    f.uid = unsafe { libc::geteuid() };
    let engine = f.dir.path().join("engine");
    let manager = &mut f.server_mut().manager;
    manager.plugins = Arc::new(Plugins::new(engine, manager.plugins.root.clone(), manager.plugins.data.clone()));
    f
}

pub(super) fn file(f: &Fixture, name: &str, text: &str) {
    fs::write(f.dir.path().join(name), text).unwrap();
}

pub(super) fn hang(f: &Fixture, function: &str) {
    let _ = fs::remove_file(f.dir.path().join(format!("js-hanging-{function}")));
    file(f, &format!("js-hang-{function}"), "");
}

pub(super) fn until(f: &Fixture, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f.dir.path().join(name).exists() {
        assert!(Instant::now() < deadline, "{name} never appeared");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn reply(body: &[u8]) -> Result<(), ManageError> {
    match ManageReply::<Value>::decode(body).unwrap() {
        ManageReply::Data { .. } => Ok(()),
        ManageReply::Error(e) => Err(e),
    }
}

pub(super) fn install(f: &Fixture, bytes: &[u8]) -> Result<(), ManageError> {
    install_version(f, bytes, None)
}

pub(super) fn install_version(f: &Fixture, bytes: &[u8], source_version: Option<&str>) -> Result<(), ManageError> {
    let path = f.dir.path().join("upload.tar.gz");
    fs::write(&path, bytes).unwrap();
    let id = package::read(bytes).ok().map(|b| b.manifest.id);
    let expected = listed(f).into_iter().find(|p| Some(&p.id) == id.as_ref()).and_then(|p| p.current.or(p.target));
    let body = serde_json::json!({
        "expected_sha256":expected.map(|r|r.sha256),
        "path": path,
        "sha256": hex::encode(Sha256::digest(bytes)),
        "source": "file",
        "scripts_ok": true,
        "source_version": source_version,
    });
    reply(&f.ask("manage.plugin_install", &body.to_string()))
}

pub(super) fn uninstall(f: &Fixture, id: &str, [stop_services, remove_packages, remove_data, force]: [bool; 4]) -> Result<(), ManageError> {
    let body = serde_json::json!({
        "id": id,
        "stop_services": stop_services,
        "remove_packages": remove_packages,
        "remove_data": remove_data,
        "force": force,
    });
    reply(&f.ask("manage.plugin_uninstall", &body.to_string()))
}

pub(super) fn retry(f: &Fixture, id: &str) -> Result<(), ManageError> {
    reply(&f.ask("manage.plugin_retry", &format!(r#"{{"id":"{id}"}}"#)))
}

pub(super) fn cancel(f: &Fixture) -> Result<(), ManageError> {
    let run = match next(&mut f.stream("manage.plugin_view", "")) {
        PluginChunk::Started { run, .. } => run,
        _ => 0,
    };
    reply(&f.ask("manage.plugin_cancel", &json!({ "run": run }).to_string()))
}

pub(super) fn next(reader: &mut BufReader<UnixStream>) -> PluginChunk {
    let ManageReply::Data { data, .. } = ManageReply::decode(&frame(reader)).unwrap() else {
        panic!()
    };
    data
}

pub(super) fn watch(reader: &mut BufReader<UnixStream>) -> Vec<PluginChunk> {
    let mut chunks = Vec::new();
    let mut seen = None;
    loop {
        let mut chunk = next(reader);
        if let PluginChunk::Started { run, .. } | PluginChunk::Done { run, .. } = &mut chunk {
            assert_eq!(*seen.get_or_insert(*run), *run);
            *run = 0;
        }
        let done = matches!(chunk, PluginChunk::Done { .. } | PluginChunk::Idle);
        match (chunks.last_mut(), chunk) {
            (Some(PluginChunk::Output { text }), PluginChunk::Output { text: more }) => text.push_str(&more),
            (_, chunk) => chunks.push(chunk),
        }
        if done {
            assert!(frame(reader).is_empty());
            return chunks;
        }
    }
}

pub(super) fn result(f: &Fixture) -> Vec<PluginChunk> {
    watch(&mut f.stream("manage.plugin_view", ""))
}

pub(super) fn done(f: &Fixture) -> PluginChunk {
    result(f).pop().unwrap()
}

pub(super) fn calls(f: &Fixture) -> Vec<String> {
    fs::read_to_string(f.dir.path().join("calls"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["function"].as_str().unwrap().to_owned())
        .collect()
}

pub(super) fn args(f: &Fixture) -> String {
    fs::read_to_string(f.dir.path().join("args")).unwrap_or_default()
}

pub(super) fn listed(f: &Fixture) -> Vec<InstalledPlugin> {
    store::list(&f.server.manager.plugins).unwrap()
}

pub(super) fn steps(chunks: &[PluginChunk]) -> Vec<PluginStep> {
    chunks
        .iter()
        .filter_map(|c| match c {
            PluginChunk::Step { step } => Some(*step),
            _ => None,
        })
        .collect()
}

pub(super) fn audit(f: &Fixture) -> Vec<String> {
    fs::read_to_string(f.server.manager.plugins.data.join("audit.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let v: Value = serde_json::from_str(line).unwrap();
            format!(
                "{} {} {}",
                v["event"].as_str().unwrap(),
                v["script"].as_str().unwrap(),
                v["result"].as_str().unwrap()
            )
        })
        .collect()
}

pub(super) fn failed(state: PluginState, step: PluginStep, cause: PluginCause) -> PluginChunk {
    PluginChunk::Done {
        run: 0,
        id: "demo".into(),
        task: match state {
            PluginState::UpdateFailed => PluginTask::Update,
            PluginState::UninstallFailed => PluginTask::Uninstall,
            _ => PluginTask::Install,
        },
        state: Some(state),
        failure: Some(PluginFailure { step, cause }),
    }
}

pub(super) fn script(kind: ScriptErrorKind, message: &str) -> PluginCause {
    PluginCause::Script { kind, message: message.into() }
}

pub(super) fn installed(task: PluginTask) -> PluginChunk {
    PluginChunk::Done {
        run: 0,
        id: "demo".into(),
        task,
        state: Some(PluginState::Installed),
        failure: None,
    }
}

pub(super) fn removed() -> PluginChunk {
    PluginChunk::Done {
        run: 0,
        id: "demo".into(),
        task: PluginTask::Uninstall,
        state: None,
        failure: None,
    }
}

pub(super) fn release(f: &Fixture, version: &str, bytes: &[u8]) -> PathBuf {
    f.server
        .manager
        .plugins
        .root
        .join("demo")
        .join(format!("{version}-{}", hex::encode(Sha256::digest(bytes))))
}

#[test]
fn install_runs_steps_in_order() {
    let f = host();
    file(&f, "installed", "redis-tools\n");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    let chunks = result(&f);
    assert_eq!(
        chunks[0],
        PluginChunk::Started {
            run: 0,
            id: "demo".into(),
            version: "1.0.0".into(),
            task: PluginTask::Install,
            retry: false
        }
    );
    assert_eq!(
        steps(&chunks),
        [PluginStep::Prepare, PluginStep::Packages, PluginStep::Install, PluginStep::Services]
    );
    assert_eq!(chunks.last(), Some(&installed(PluginTask::Install)));
    let text: String = chunks
        .iter()
        .filter_map(|c| match c {
            PluginChunk::Output { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        text.starts_with("started prepare\nran prepare\n") && text.ends_with("Enabled and started b.service.\n"),
        "{text}"
    );
    assert!(
        matches!(&chunks[2], PluginChunk::Output { text } if text == "started prepare\nran prepare\n"),
        "{chunks:?}"
    );
    assert_eq!(calls(&f), ["prepare", "install"]);
    let args = args(&f);
    let systemctl: Vec<&str> = args.lines().filter(|l| l.starts_with("systemctl")).collect();
    assert_eq!(systemctl, ["systemctl enable --now a.service", "systemctl enable --now b.service"]);
    assert!(args.contains(
        "apt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove -o APT::Cmd::Pattern-Only=true redis-server\n"
    ));
    let list = listed(&f);
    let plugin = &list[0];
    assert_eq!(
        (plugin.state, plugin.adopted, plugin.added.clone(), plugin.target.is_none()),
        (PluginState::Installed, false, vec!["redis-server".to_string()], true)
    );
    assert_eq!(plugin.current.as_ref().unwrap().version, "1.0.0");
    assert_eq!(
        audit(&f),
        ["install prepare ok", "install packages ok", "install install ok", "install services ok"]
    );
    let kept = fs::read_to_string(f.server.manager.plugins.data.join("demo/output")).unwrap();
    assert!(
        kept.starts_with("started prepare\n") && kept.ends_with("Enabled and started b.service.\n"),
        "{kept}"
    );
}

#[test]
fn failure_stops_and_retry_resumes_at_the_failed_step() {
    let f = host();
    file(&f, "js-fail-install", &"x".repeat(3000));
    install(&f, &archive("demo", "1.0.0")).unwrap();
    let PluginChunk::Done { failure: Some(failure), .. } = done(&f) else {
        panic!()
    };
    assert!(matches!(failure.cause, PluginCause::Script { message, .. } if message.len() <= 2048 && message.ends_with('…')));
    file(&f, "js-fail-install", "Port 6379 is taken");
    retry(&f, "demo").unwrap();
    assert_eq!(
        done(&f),
        failed(
            PluginState::InstallFailed,
            PluginStep::Install,
            script(ScriptErrorKind::Fail, "Port 6379 is taken")
        )
    );
    assert_eq!(calls(&f), ["prepare", "install", "install"]);
    assert!(!args(&f).contains("systemctl"));
    let plugin = &listed(&f)[0];
    assert_eq!((plugin.state, plugin.step), (PluginState::InstallFailed, Some(PluginStep::Install)));
    assert!(plugin.output.as_ref().unwrap().contains("started install\n"));
    retry(&f, "demo").unwrap();
    let chunks = result(&f);
    assert!(matches!(chunks[0], PluginChunk::Started { retry: true, .. }));
    assert_eq!(steps(&chunks), [PluginStep::Install]);
    assert_eq!(
        chunks.last(),
        Some(&failed(
            PluginState::InstallFailed,
            PluginStep::Install,
            script(ScriptErrorKind::Fail, "Port 6379 is taken")
        ))
    );
    fs::remove_file(f.dir.path().join("js-fail-install")).unwrap();
    retry(&f, "demo").unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    assert_eq!(calls(&f), ["prepare", "install", "install", "install", "install"]);
    assert_eq!(args(&f).matches("systemctl enable --now a.service").count(), 1);
    assert_eq!(listed(&f)[0].state, PluginState::Installed);
    assert_eq!(
        retry(&f, "demo"),
        Err(ManageError::Plugin {
            fault: PluginFault::State {
                state: Some(PluginState::Installed)
            }
        })
    );
    assert_eq!(retry(&f, "other"), Err(ManageError::NotFound));
    assert_eq!(retry(&f, "../x"), Err(ManageError::Invalid));
    assert!(audit(&f).contains(&"retry install fail".to_string()) && audit(&f).ends_with(&["retry install ok".into(), "retry services ok".into()]));
}

#[test]
fn update_keeps_the_old_version_until_switch() {
    let f = host();
    let (old, new) = (archive("demo", "1.0.0"), archive("demo", "1.1.0"));
    install(&f, &old).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    file(&f, "js-fail-update", "migration failed");
    install(&f, &new).unwrap();
    let chunks = result(&f);
    assert!(matches!(&chunks[0], PluginChunk::Started { task: PluginTask::Update, version, .. } if version == "1.1.0"));
    assert_eq!(
        chunks.last(),
        Some(&failed(
            PluginState::UpdateFailed,
            PluginStep::Update,
            script(ScriptErrorKind::Fail, "migration failed")
        ))
    );
    let update: Value = serde_json::from_str(fs::read_to_string(f.dir.path().join("calls")).unwrap().lines().last().unwrap()).unwrap();
    assert_eq!(
        (update["function"].as_str(), update["ctx"]["old_version"].as_str()),
        (Some("update"), Some("1.0.0"))
    );
    let plugin = &listed(&f)[0];
    assert_eq!(
        (
            plugin.state,
            plugin.current.as_ref().unwrap().version.as_str(),
            plugin.target.as_ref().unwrap().version.as_str()
        ),
        (PluginState::UpdateFailed, "1.0.0", "1.1.0")
    );
    assert!(release(&f, "1.0.0", &old).is_dir() && release(&f, "1.1.0", &new).is_dir());
    fs::remove_file(f.dir.path().join("js-fail-update")).unwrap();
    retry(&f, "demo").unwrap();
    let chunks = result(&f);
    assert_eq!(steps(&chunks), [PluginStep::Update, PluginStep::Switch]);
    assert_eq!(chunks.last(), Some(&installed(PluginTask::Update)));
    let plugin = &listed(&f)[0];
    assert_eq!((plugin.current.as_ref().unwrap().version.as_str(), plugin.target.is_none()), ("1.1.0", true));
    assert!(!release(&f, "1.0.0", &old).exists() && release(&f, "1.1.0", &new).is_dir());
}

#[test]
fn uninstall_flags_are_independent() {
    for flags in 0..8 {
        let [stop_services, remove_packages, remove_data] = [flags & 1 != 0, flags & 2 != 0, flags & 4 != 0];
        let f = host();
        file(&f, "installed", "redis-tools\n");
        install(&f, &archive("demo", "1.0.0")).unwrap();
        assert_eq!(done(&f), installed(PluginTask::Install));
        let data = f.server.manager.plugins.data.join("demo/data");
        fs::write(data.join("keep"), "user data").unwrap();
        fs::remove_file(f.dir.path().join("args")).unwrap();
        uninstall(&f, "demo", [stop_services, remove_packages, remove_data, false]).unwrap();
        let chunks = result(&f);
        let what = format!("stop {stop_services} packages {remove_packages} data {remove_data}");
        assert_eq!(chunks.last(), Some(&removed()), "{what}");
        let mut expected = vec![PluginStep::Uninstall, PluginStep::Remove];
        if stop_services {
            expected.insert(0, PluginStep::StopServices);
        }
        if remove_packages {
            expected.insert(expected.len() - 1, PluginStep::RemovePackages);
        }
        assert_eq!(steps(&chunks), expected, "{what}");
        let args = args(&f);
        let systemctl: Vec<&str> = args.lines().filter(|l| l.starts_with("systemctl")).collect();
        let stopped: &[&str] = if stop_services {
            &[
                "systemctl show -p LoadState --value a.service",
                "systemctl disable --now a.service",
                "systemctl show -p LoadState --value b.service",
                "systemctl disable --now b.service",
            ]
        } else {
            &[]
        };
        assert_eq!(systemctl, stopped, "{what}");
        assert_eq!(args.contains("dpkg --remove redis-server\n"), remove_packages, "{what}: {args}");
        assert!(!args.contains("redis-tools\n") || !args.contains("--remove"), "{what}: {args}");
        assert_eq!(data.join("keep").exists(), !remove_data, "{what}");
        assert_eq!(calls(&f), ["prepare", "install", "uninstall"], "{what}");
        assert_eq!(listed(&f), [], "{what}");
        assert!(!f.server.manager.plugins.root.join("demo").exists(), "{what}");
        assert!(!f.server.manager.plugins.data.join("demo/state.json").exists(), "{what}");
    }
}

#[test]
fn uninstall_stops_only_managed_units_and_ends_at_the_first_that_fails() {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    file(&f, "stuck-a.service", "");
    fs::remove_file(f.dir.path().join("args")).unwrap();
    uninstall(&f, "demo", [true, true, true, false]).unwrap();
    assert_eq!(
        done(&f),
        failed(
            PluginState::UninstallFailed,
            PluginStep::StopServices,
            PluginCause::Service {
                unit: "a.service".into(),
                message: "Failed to stop a.service".into()
            }
        )
    );
    assert_eq!(calls(&f), ["prepare", "install"], "uninstall does not run");
    assert_eq!(
        args(&f),
        "systemctl show -p LoadState --value a.service\nsystemctl disable --now a.service\n",
        "b.service is not asked"
    );
    fs::remove_file(f.dir.path().join("stuck-a.service")).unwrap();
    fs::remove_file(f.dir.path().join("args")).unwrap();
    file(&f, "gone-a.service", "");
    retry(&f, "demo").unwrap();
    assert_eq!(done(&f), removed());
    let args = args(&f);
    let systemctl: Vec<&str> = args.lines().filter(|l| l.starts_with("systemctl")).collect();
    assert_eq!(
        systemctl,
        [
            "systemctl show -p LoadState --value a.service",
            "systemctl show -p LoadState --value b.service",
            "systemctl disable --now b.service"
        ],
        "a unit that is not installed is skipped"
    );
    assert!(args.contains("dpkg --remove redis-server redis-tools\n"), "{args}");
}

#[test]
fn a_held_plugin_is_busy_for_every_task() {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    let held = f.server.manager.plugins.hold("demo").unwrap();
    let state = fs::read(f.server.manager.plugins.data.join("demo/state.json")).unwrap();
    assert_eq!(install(&f, &archive("demo", "1.1.0")), Err(ManageError::Busy));
    assert_eq!(uninstall(&f, "demo", [false, false, false, false]), Err(ManageError::Busy));
    assert_eq!(uninstall(&f, "demo", [false, false, false, true]), Err(ManageError::Busy));
    assert_eq!(fs::read(f.server.manager.plugins.data.join("demo/state.json")).unwrap(), state);
    assert_eq!(f.server.manager.plugins.root.join("demo").read_dir().unwrap().count(), 1, "nothing unpacked");
    install(&f, &archive("other", "1.0.0")).unwrap();
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: Some(PluginState::Installed),
            ..
        }
    ));
    drop(held);
    file(&f, "js-fail-update", "no");
    install(&f, &archive("demo", "1.1.0")).unwrap();
    done(&f);
    let _held = f.server.manager.plugins.hold("demo").unwrap();
    assert_eq!(retry(&f, "demo"), Err(ManageError::Busy));
}

#[test]
fn a_script_runs_only_from_its_checked_directory() {
    let f = host();
    let bytes = archive("demo", "1.0.0");
    install(&f, &bytes).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    file(&f, "hold-show-a.service", "");
    uninstall(&f, "demo", [true, false, false, false]).unwrap();
    until(&f, "showing-a.service");
    fs::set_permissions(release(&f, "1.0.0", &bytes), fs::Permissions::from_mode(0o775)).unwrap();
    fs::remove_file(f.dir.path().join("hold-show-a.service")).unwrap();
    let PluginChunk::Done { failure: Some(failure), .. } = done(&f) else {
        panic!()
    };
    assert_eq!(failure.step, PluginStep::Uninstall);
    assert!(
        matches!(&failure.cause, PluginCause::System { message } if message.contains("package directory")),
        "{failure:?}"
    );
    assert_eq!(calls(&f), ["prepare", "install"]);
}

#[test]
fn a_cancelled_task_starts_nothing_further() {
    for (unit, step) in [("a.service", PluginStep::StopServices), ("b.service", PluginStep::Uninstall)] {
        let f = host();
        install(&f, &without_scripts("demo", "1.0.0")).unwrap();
        assert_eq!(done(&f), installed(PluginTask::Install));
        assert!(calls(&f).is_empty(), "a package without server.js runs no engine");
        fs::remove_file(f.dir.path().join("args")).unwrap();
        file(&f, "gone-b.service", "");
        file(&f, &format!("hold-show-{unit}"), "");
        uninstall(&f, "demo", [true, true, false, false]).unwrap();
        until(&f, &format!("showing-{unit}"));
        cancel(&f).unwrap();
        fs::remove_file(f.dir.path().join(format!("hold-show-{unit}"))).unwrap();
        let cause = script(ScriptErrorKind::Cancelled, "cancelled");
        assert_eq!(done(&f), failed(PluginState::UninstallFailed, step, cause), "{unit}");
        let last = format!("systemctl show -p LoadState --value {unit}\n");
        assert!(args(&f).ends_with(&last), "no command starts after the cancel: {}", args(&f));
    }
}

#[test]
fn force_removes_only_the_registration() {
    let f = host();
    let state = |state| {
        Err(ManageError::Plugin {
            fault: PluginFault::State { state: Some(state) },
        })
    };
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    assert_eq!(uninstall(&f, "demo", [false, false, false, true]), state(PluginState::Installed));
    assert_eq!(uninstall(&f, "demo", [true, false, false, true]), Err(ManageError::Invalid));
    assert_eq!(uninstall(&f, "demo", [false, true, false, true]), Err(ManageError::Invalid));
    file(&f, "js-fail-update", "no");
    install(&f, &archive("demo", "1.1.0")).unwrap();
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: Some(PluginState::UpdateFailed),
            ..
        }
    ));
    fs::remove_file(f.dir.path().join("args")).unwrap();
    let before = calls(&f);
    uninstall(&f, "demo", [false, false, false, true]).unwrap();
    let chunks = result(&f);
    assert_eq!(steps(&chunks), [PluginStep::Remove]);
    assert_eq!(chunks.last(), Some(&removed()));
    assert_eq!((calls(&f), args(&f)), (before, String::new()), "no script, service or package step");
    assert!(f.server.manager.plugins.data.join("demo/data").is_dir(), "data kept unless asked");
    assert!(!f.server.manager.plugins.root.join("demo").exists() && listed(&f).is_empty());
    assert!(audit(&f).ends_with(&["force remove ok".into()]));

    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    fs::write(f.server.manager.plugins.data.join("demo/state.json"), "{").unwrap();
    assert_eq!(uninstall(&f, "demo", [false, false, true, false]), state(PluginState::Damaged));
    assert_eq!(retry(&f, "demo"), state(PluginState::Damaged));
    let before = calls(&f);
    uninstall(&f, "demo", [false, false, true, true]).unwrap();
    assert_eq!(
        done(&f),
        PluginChunk::Done {
            run: 0,
            id: "demo".into(),
            task: PluginTask::Uninstall,
            state: None,
            failure: None
        }
    );
    assert_eq!(calls(&f), before);
    assert!(!f.server.manager.plugins.data.join("demo").exists() && !f.server.manager.plugins.root.join("demo").exists());
    assert_eq!(uninstall(&f, "demo", [false, false, false, true]), Err(ManageError::NotFound));
}

#[test]
fn cancel_kills_the_script_but_not_the_package_manager() {
    let f = host();
    assert_eq!(cancel(&f), Err(ManageError::NotFound));
    hang(&f, "prepare");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    cancel(&f).unwrap();
    assert_eq!(
        done(&f),
        failed(PluginState::InstallFailed, PluginStep::Prepare, script(ScriptErrorKind::Cancelled, "cancelled"))
    );
    crate::exec::tests::assert_gone(&f.dir);
    assert_eq!(audit(&f), ["cancel prepare ok", "install prepare cancelled"]);
    fs::remove_file(f.dir.path().join("js-hang-prepare")).unwrap();
    file(&f, "wait", "");
    retry(&f, "demo").unwrap();
    until(&f, "installing");
    assert_eq!(cancel(&f), Err(ManageError::Busy));
    fs::remove_file(f.dir.path().join("wait")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    assert_eq!(listed(&f)[0].added, ["redis-server", "redis-tools"]);
    assert_eq!(cancel(&f), Err(ManageError::NotFound));
}

#[test]
fn one_task_at_a_time_and_busy_never_queues() {
    let f = host();
    hang(&f, "prepare");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    assert_eq!(install(&f, &archive("other", "1.0.0")), Err(ManageError::Busy));
    assert_eq!(install(&f, &archive("demo", "1.0.0")), Err(ManageError::Busy));
    assert_eq!(retry(&f, "demo"), Err(ManageError::Busy));
    assert_eq!(uninstall(&f, "demo", [false, false, false, false]), Err(ManageError::Busy));
    assert_eq!(super::packages::start(&f), Err(ManageError::Busy));
    assert_eq!(
        reply(&f.ask("manage.service_action", r#"{"scope":"system","unit":"rokan-agent.service","action":"restart"}"#)),
        Err(ManageError::Busy)
    );
    assert!(
        f.dir.path().join("js-hang-prepare").exists() && calls(&f) == ["prepare"],
        "all answered while the task runs"
    );
    assert!(
        !crate::flock(&fs::File::open(&f.server.manager.directory).unwrap()).unwrap(),
        "the data-directory flock is held"
    );
    let list = ManageReply::<Vec<InstalledPlugin>>::decode(&f.ask("manage.plugin_list", "")).unwrap();
    assert!(matches!(list, ManageReply::Data { data, .. } if data[0].state == PluginState::Installing && data[0].step == Some(PluginStep::Prepare)));
    assert!(!f.dir.path().join("args").exists() || !args(&f).contains("other"));
    assert!(!f.server.manager.plugins.root.join("other").exists());
    cancel(&f).unwrap();
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: Some(PluginState::InstallFailed),
            ..
        }
    ));
    assert!(crate::flock(&fs::File::open(&f.server.manager.directory).unwrap()).unwrap());
}

#[test]
fn a_claimed_task_slot_is_busy_before_anything_is_unpacked() {
    let f = host();
    let claim = f.server.manager.plugins.job.claim().unwrap();
    assert_eq!(install(&f, &archive("demo", "1.0.0")), Err(ManageError::Busy));
    assert!(!f.server.manager.plugins.root.join("demo").exists() && !f.server.manager.plugins.data.join("demo").exists());
    drop(claim);
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
}

#[test]
fn uninstall_leaves_the_services_of_a_failed_update_alone() {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    file(&f, "js-fail-update", "no");
    let next = package::write(
        manifest("demo", "1.1.0").replace("b.service", "c.service").as_bytes(),
        &[Entry {
            path: "server.js".into(),
            executable: false,
            data: b"export function update() {}".to_vec(),
        }],
    );
    install(&f, &next).unwrap();
    assert!(matches!(
        done(&f),
        PluginChunk::Done {
            state: Some(PluginState::UpdateFailed),
            ..
        }
    ));
    fs::remove_file(f.dir.path().join("args")).unwrap();
    uninstall(&f, "demo", [true, false, false, false]).unwrap();
    assert_eq!(done(&f), removed());
    let stopped: Vec<String> = args(&f)
        .lines()
        .filter_map(|l| l.strip_prefix("systemctl disable --now ").map(Into::into))
        .collect();
    assert_eq!(stopped, ["a.service", "b.service"]);

    file(&f, "js-fail-install", "no");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    done(&f);
    fs::remove_file(f.dir.path().join("args")).unwrap();
    uninstall(&f, "demo", [true, false, false, false]).unwrap();
    assert_eq!(done(&f), removed());
    assert_eq!(args(&f).matches("disable --now").count(), 2, "without a current release those of the target");
}

#[test]
fn a_package_install_excludes_a_plugin_task() {
    let f = host();
    super::packages::package(&f, "apt-get");
    fake(&f.dir, "systemctl", "exit 0");
    file(&f, "wait", "");
    super::packages::start(&f).unwrap();
    assert_eq!(install(&f, &archive("demo", "1.0.0")), Err(ManageError::Busy));
    assert!(!f.server.manager.plugins.root.join("demo").exists());
    fs::remove_file(f.dir.path().join("wait")).unwrap();
    super::packages::result(&f);
}

#[test]
fn stop_cancels_scripts_and_waits_for_packages() {
    let stop = |f: &Fixture| {
        let (mut client, agent) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        crate::serve::admit(&f.server, agent);
        client.write_all(b"agent.stop 0\n").unwrap();
        client
    };
    let stopped = |mut client: UnixStream| {
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "ok 0\n");
    };
    let f = host();
    hang(&f, "uninstall");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    assert_eq!(done(&f), installed(PluginTask::Install));
    uninstall(&f, "demo", [false, false, false, false]).unwrap();
    until(&f, "js-hanging-uninstall");
    stopped(stop(&f));
    crate::exec::tests::assert_gone(&f.dir);
    let plugin = &listed(&f)[0];
    assert_eq!(
        (plugin.state, plugin.failure.clone()),
        (
            PluginState::UninstallFailed,
            Some(PluginFailure {
                step: PluginStep::Uninstall,
                cause: script(ScriptErrorKind::Cancelled, "cancelled")
            })
        )
    );

    let f = host();
    file(&f, "wait", "");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "installing");
    let client = stop(&f);
    while !f.server.manager.limits.stopping.load(std::sync::atomic::Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(10));
    }
    fs::remove_file(f.dir.path().join("wait")).unwrap();
    stopped(client);
    assert!(
        fs::read_to_string(f.dir.path().join("installed")).unwrap().contains("redis-server"),
        "stop returned before the package manager"
    );
    let plugin = &listed(&f)[0];
    assert_eq!(plugin.added, ["redis-server", "redis-tools"], "what the package manager installed is recorded");
    assert_eq!(
        (plugin.state, plugin.failure.clone()),
        (
            PluginState::InstallFailed,
            Some(PluginFailure {
                step: PluginStep::Install,
                cause: script(ScriptErrorKind::Cancelled, "cancelled")
            })
        )
    );
    assert_eq!(calls(&f), ["prepare"]);
}

#[test]
fn upgrade_is_busy_during_a_plugin_task() {
    let f = host();
    hang(&f, "prepare");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    until(&f, "js-hanging-prepare");
    let mut header = String::new();
    f.stream("agent.upgrade", "{}").read_line(&mut header).unwrap();
    assert_eq!(header, "error busy\n");
    cancel(&f).unwrap();
    done(&f);
}

#[test]
fn view_reconnects_to_the_running_task() {
    let f = host();
    assert_eq!(result(&f), [PluginChunk::Idle]);
    hang(&f, "install");
    install(&f, &archive("demo", "1.0.0")).unwrap();
    let mut first = f.stream("manage.plugin_view", "");
    let mut seen = String::new();
    while !seen.contains("started install") {
        if let PluginChunk::Output { text } = next(&mut first) {
            seen += &text;
        }
    }
    drop(first);
    until(&f, "js-hanging-install");
    let plugin = &listed(&f)[0];
    assert_eq!(
        (plugin.state, plugin.step),
        (PluginState::Installing, Some(PluginStep::Install)),
        "each step is saved as it starts"
    );
    let mut second = f.stream("manage.plugin_view", "");
    assert!(matches!(next(&mut second), PluginChunk::Started { retry: false, .. }));
    fs::remove_file(f.dir.path().join("js-hang-install")).unwrap();
    let chunks = watch(&mut second);
    assert_eq!(
        steps(&chunks),
        [PluginStep::Prepare, PluginStep::Packages, PluginStep::Install, PluginStep::Services]
    );
    let install = chunks.iter().position(|c| *c == PluginChunk::Step { step: PluginStep::Install }).unwrap();
    assert!(
        matches!(&chunks[install + 1], PluginChunk::Output { text } if text == "started install\nran install\n"),
        "{chunks:?}"
    );
    assert_eq!(chunks.last(), Some(&installed(PluginTask::Install)));
}

fn data(f: &Fixture, request: &str, body: Value) -> Value {
    let body = if body.is_null() { String::new() } else { body.to_string() };
    let reply: Value = serde_json::from_slice(&f.ask(request, &body)).unwrap();
    reply.get("data").cloned().unwrap_or(reply)
}

#[test]
fn a_cancel_ends_only_the_run_it_names() {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    let Value::Object(ended) = serde_json::from_slice::<Value>(&frame(&mut f.stream("manage.plugin_view", ""))).unwrap()["data"]["started"].clone() else {
        panic!()
    };
    done(&f);
    hang(&f, "actions.backup");
    let action = json!({ "id": "demo", "action": "backup", "args": { "password": "x" } });
    let started = data(&f, "manage.plugin_action", action);
    until(&f, "js-hanging-actions.backup");
    let run = &started["started"]["run"];
    assert!(run.is_u64() && ended["run"].is_u64() && *run != ended["run"], "{started} {ended:?}");
    assert_eq!(
        data(&f, "manage.plugin_cancel", json!({ "run": ended["run"] })),
        json!({ "error": "not_found" })
    );
    assert!(audit(&f).last().unwrap().starts_with("install"), "a refused cancel is not recorded");
    let mut viewer = f.stream("manage.plugin_view", "");
    assert_eq!(serde_json::from_slice::<Value>(&frame(&mut viewer)).unwrap()["data"]["started"]["run"], *run);
    assert_eq!(data(&f, "manage.plugin_cancel", json!({ "run": run })), Value::Null);
    let mut last = Value::Null;
    while let body = frame(&mut viewer)
        && !body.is_empty()
    {
        last = serde_json::from_slice(&body).unwrap();
    }
    assert_eq!(last["data"]["done"]["run"], *run);
    assert_eq!(
        data(&f, "manage.plugin_cancel", json!({ "run": run })),
        json!({ "error": "not_found" }),
        "it has ended"
    );
}

#[test]
fn a_failed_uninstall_says_what_a_retry_will_do() {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    done(&f);
    let choices = || data(&f, "manage.plugin_list", Value::Null)[0]["uninstall"].clone();
    assert!(choices().is_null());
    hang(&f, "uninstall");
    file(&f, "js-fail-uninstall", "no");
    uninstall(&f, "demo", [true, false, true, false]).unwrap();
    until(&f, "js-hanging-uninstall");
    let expected = json!({ "stop_services": true, "remove_packages": false, "remove_data": true });
    assert_eq!(choices(), expected, "while it runs");
    fs::remove_file(f.dir.path().join("js-hang-uninstall")).unwrap();
    done(&f);
    assert_eq!(choices(), expected, "after it failed");
}

#[test]
fn wrong_reviewed_hash_keeps_the_installed_record() {
    let f = host();
    install(&f, &archive("demo", "1.0.0")).unwrap();
    done(&f);
    let before = listed(&f);
    let bytes = archive("demo", "2.0.0");
    let path = f.dir.path().join("upload.tar.gz");
    fs::write(&path, &bytes).unwrap();
    let body = json!({"path":path,"sha256":hex::encode(Sha256::digest(&bytes)),"source":"file","scripts_ok":true,"expected_sha256":"a".repeat(64)});
    assert_eq!(
        reply(&f.ask("manage.plugin_install", &body.to_string())),
        Err(ManageError::Plugin {
            fault: PluginFault::State {
                state: Some(PluginState::Installed)
            }
        })
    );
    assert_eq!(listed(&f), before);
}
